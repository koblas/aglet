# Linux toolchain for the spike (#699): the pinned Rust plus clang 21, the
# same versions devenv.nix gives on macOS. Build and run per README.md.
# llvm.sh is not pinned: it installs the current clang 21 point release.
FROM rust:1.100.1-bookworm
RUN apt-get update \
 && apt-get install -y --no-install-recommends wget gnupg ca-certificates lsb-release software-properties-common \
 && wget -qO /tmp/llvm.sh https://apt.llvm.org/llvm.sh \
 && bash /tmp/llvm.sh 21 \
 && apt-get install -y --no-install-recommends musl-tools \
 && rm -rf /var/lib/apt/lists/*
RUN rustup target add "$(uname -m)-unknown-linux-musl"
ENV CLANG=clang-21
WORKDIR /src
