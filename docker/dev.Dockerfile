# syntax=docker/dockerfile:1

FROM docker.io/nvidia/cuda:13.0.0-devel-ubuntu24.04

ENV DEBIAN_FRONTEND=noninteractive
ENV CARGO_HOME=/opt/cargo
ENV RUSTUP_HOME=/opt/rustup
ENV PATH="${CARGO_HOME}/bin:${PATH}"

RUN --mount=type=bind,source=.,target=/tmp/aispy \
    cd /tmp/aispy && ./scripts/setup-dev.sh

WORKDIR /workspaces
