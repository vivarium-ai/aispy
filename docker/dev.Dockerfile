# syntax=docker/dockerfile:1

FROM docker.io/nvidia/cuda:13.5.0-devel-ubuntu26.04

ENV DEBIAN_FRONTEND=noninteractive
ENV CARGO_HOME=/opt/cargo
ENV RUSTUP_HOME=/opt/rustup
ENV PATH="${CARGO_HOME}/bin:${PATH}"

RUN --mount=type=bind,source=.,target=/tmp/aispy \
    cd /tmp/aispy && ./scripts/setup-dev.sh

RUN ln -s /root/.duckdb/cli/latest/duckdb /usr/local/bin/duckdb

WORKDIR /workspaces
