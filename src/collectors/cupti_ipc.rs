//! Versioned IPC framing between a workload-local CUPTI capture agent and AiSpy.
//!
//! The wire format uses little-endian integers and has no Rust ABI dependency.
//! A frame is `magic[4], version:u16, kind:u16, payload_len:u32, payload`.
//! The initial protocol carries only fixed-width activity metadata; no CUPTI
//! pointers, C structs, or device-specific ABI layouts cross this boundary.

use std::io::{self, Read, Write};

const MAGIC: [u8; 4] = *b"ASCP";
const VERSION: u16 = 1;
const MAX_PAYLOAD: usize = 4096;
const HEADER_LEN: usize = 12;

/// Activity identity and timing supplied by the workload-local capture agent.
/// Times remain in the CUPTI timestamp domain until calibrated/normalized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    pub kind: ActivityKind,
    pub device_id: u32,
    pub context_id: u32,
    pub stream_id: u32,
    pub correlation_id: u64,
    pub start_ns: u64,
    pub end_ns: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Kernel,
    Memcpy,
}

/// A protocol message. `Hello` precedes activity records; `End` marks a
/// complete flush, while EOF without `End` indicates incomplete capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    Hello { pid: u32 },
    Activity(Activity),
    End { dropped_records: u64 },
}

impl Message {
    const fn tag(self) -> u16 {
        match self {
            Self::Hello { .. } => 1,
            Self::Activity(_) => 2,
            Self::End { .. } => 3,
        }
    }

    fn payload(self) -> Vec<u8> {
        let mut bytes = Vec::new();
        match self {
            Self::Hello { pid } => bytes.extend_from_slice(&pid.to_le_bytes()),
            Self::Activity(a) => {
                let kind: u16 = match a.kind {
                    ActivityKind::Kernel => 1,
                    ActivityKind::Memcpy => 2,
                };
                bytes.extend_from_slice(&kind.to_le_bytes());
                bytes.extend_from_slice(&0u16.to_le_bytes()); // reserved
                for value in [a.device_id, a.context_id, a.stream_id] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                for value in [a.correlation_id, a.start_ns, a.end_ns, a.bytes] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
            Self::End { dropped_records } => {
                bytes.extend_from_slice(&dropped_records.to_le_bytes());
            }
        }
        bytes
    }
}

/// Write one complete message to a byte stream.
///
/// # Errors
/// Returns an I/O error if the stream cannot accept the entire frame.
pub fn write_message(writer: &mut impl Write, message: Message) -> io::Result<()> {
    let payload = message.payload();
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "payload too large"))?;
    writer.write_all(&MAGIC)?;
    writer.write_all(&VERSION.to_le_bytes())?;
    writer.write_all(&message.tag().to_le_bytes())?;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(&payload)
}

fn read_u16(bytes: &[u8]) -> io::Result<u16> {
    let value: [u8; 2] = bytes
        .get(..2)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "truncated u16"))?
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid u16"))?;

    Ok(u16::from_le_bytes(value))
}

fn read_u32(bytes: &[u8]) -> io::Result<u32> {
    let value: [u8; 4] = bytes
        .get(..4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "truncated u32"))?
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid u32"))?;

    Ok(u32::from_le_bytes(value))
}

fn read_u64(bytes: &[u8]) -> io::Result<u64> {
    let value: [u8; 8] = bytes
        .get(..8)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "truncated u64"))?
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid u64"))?;

    Ok(u64::from_le_bytes(value))
}

/// Read a frame. Clean EOF at a frame boundary returns `None`; partial frames
/// and unsupported protocol versions are errors.
///
/// # Errors
/// Returns an I/O error on truncation, invalid framing, or read failure.
pub fn read_message(reader: &mut impl Read) -> io::Result<Option<Message>> {
    let mut header = [0u8; HEADER_LEN];
    if reader.read(&mut header[..1])? == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut header[1..])?;
    if header[..4] != MAGIC {
        return Err(invalid("invalid CUPTI IPC magic"));
    }
    let version = u16::from_le_bytes([header[4], header[5]]);
    if version != VERSION {
        return Err(invalid("unsupported CUPTI IPC version"));
    }
    let tag = u16::from_le_bytes([header[6], header[7]]);
    let len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    if len > MAX_PAYLOAD {
        return Err(invalid("CUPTI IPC frame exceeds size limit"));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    let message = match (tag, len) {
        (1, 4) => Message::Hello {
            pid: u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
        },
        (2, 48) => {
            let kind = match read_u16(&payload)? {
                1 => ActivityKind::Kernel,
                2 => ActivityKind::Memcpy,
                _ => return Err(invalid("unknown CUPTI activity kind")),
            };
            if payload[2..4] != [0, 0] {
                return Err(invalid("nonzero reserved activity field"));
            }
            let u32_at = |offset| read_u32(&payload[offset..offset + 4]);
            let u64_at = |offset| read_u64(&payload[offset..offset + 8]);

            let activity = Activity {
                kind,
                device_id: u32_at(4)?,
                context_id: u32_at(8)?,
                stream_id: u32_at(12)?,
                correlation_id: u64_at(16)?,
                start_ns: u64_at(24)?,
                end_ns: u64_at(32)?,
                bytes: u64_at(40)?,
            };
            if activity.end_ns < activity.start_ns {
                return Err(invalid("activity ends before it starts"));
            }
            Message::Activity(activity)
        }
        (3, 8) => Message::End {
            dropped_records: read_u64(&payload)?,
        },
        _ => return Err(invalid("unknown CUPTI IPC message or invalid payload size")),
    };
    Ok(Some(message))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::{Activity, ActivityKind, MAX_PAYLOAD, Message, read_message, write_message};
    use std::io::{Cursor, ErrorKind};

    #[test]
    fn round_trip_sequence() {
        let messages = [
            Message::Hello { pid: 42 },
            Message::Activity(Activity {
                kind: ActivityKind::Kernel,
                device_id: 2,
                context_id: 3,
                stream_id: 4,
                correlation_id: 5,
                start_ns: 100,
                end_ns: 200,
                bytes: 0,
            }),
            Message::End { dropped_records: 7 },
        ];
        let mut bytes = Vec::new();
        for message in messages {
            write_message(&mut bytes, message).unwrap();
        }
        let mut reader = Cursor::new(bytes);
        for expected in messages {
            assert_eq!(read_message(&mut reader).unwrap(), Some(expected));
        }
        assert_eq!(read_message(&mut reader).unwrap(), None);
    }

    #[test]
    fn truncated_frame_is_rejected() {
        let mut bytes = Vec::new();
        write_message(&mut bytes, Message::Hello { pid: 7 }).unwrap();
        bytes.pop();
        assert_eq!(
            read_message(&mut Cursor::new(bytes)).unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn wrong_version_is_rejected() {
        let mut bytes = Vec::new();
        write_message(&mut bytes, Message::Hello { pid: 7 }).unwrap();
        bytes[4] = 2;
        assert_eq!(
            read_message(&mut Cursor::new(bytes)).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn oversized_payload_is_rejected_without_allocation() {
        let mut bytes = Vec::new();
        write_message(&mut bytes, Message::Hello { pid: 7 }).unwrap();
        bytes[8..12].copy_from_slice(&u32::try_from(MAX_PAYLOAD + 1).unwrap().to_le_bytes());
        assert_eq!(
            read_message(&mut Cursor::new(bytes)).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
}
