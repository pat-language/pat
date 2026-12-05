#!/bin/bash
# The Linux release archive, built in a Debian 11 container (glibc 2.31):
# the binaries and the shims then run on the distributions of that
# glibc and every later one, whatever the build machine's glibc.
#
#   tools/dist_docker.sh [outdir]     # default outdir: target/dist/docker
#   DOCKER="sudo docker" tools/dist_docker.sh
#
# Runs tools/dist.sh in the container as the calling user, on this tree
# (mounted). The toolchain is rust-toolchain.toml's; the crates and the
# builds are kept under the outdir between runs. Set PAT_BUILD_COMMIT
# when the tree is not a git checkout.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd)
rel=${1:-target/dist/docker}
mkdir -p "$rel"
case "$(cd "$rel" && pwd)" in
  "$root"/*) ;;
  *) echo "dist_docker: the outdir must be inside the tree (it is mounted with it)" >&2; exit 2 ;;
esac
rel=${rel#./}
docker=${DOCKER:-docker}
toolchain=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
image=pat-dist-bullseye:$toolchain
commit=${PAT_BUILD_COMMIT:-$(git rev-parse HEAD 2>/dev/null || echo unknown)}
$docker build -t "$image" --build-arg TOOLCHAIN="$toolchain" - <<'EOF'
FROM debian:bullseye
ARG TOOLCHAIN
# the packages from the Debian snapshot the image was made from (the
# image's sources.list names it): the live mirrors of Debian 11, past
# its support, no longer serve every package their index names
RUN sed -i -e 's|^deb http://deb.debian.org|# deb http://deb.debian.org|' \
      -e 's|^# deb http://snapshot|deb [check-valid-until=no] http://snapshot|' /etc/apt/sources.list \
 && apt-get update \
 && apt-get install -y --no-install-recommends build-essential ca-certificates curl zlib1g-dev \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$TOOLCHAIN" \
 && chmod -R a+rwX /opt/rustup /opt/cargo
EOF
$docker run --rm --user "$(id -u):$(id -g)" \
  -e HOME=/tmp -e CARGO_HOME="/src/$rel/cargo-home" -e PAT_BUILD_COMMIT="$commit" \
  -v "$root:/src" -w /src "$image" tools/dist.sh "$rel"
