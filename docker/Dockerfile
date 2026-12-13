FROM rust:1.98.1-bookworm

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
 && rm -rf /var/lib/apt/lists/* \
 && rustup component add clippy \
 && useradd --create-home --uid 1000 tester \
 && mkdir -p /app /target \
 && chown tester:tester /app /target

USER tester
WORKDIR /app
ENV CARGO_TARGET_DIR=/target

# Fetch crates from the manifests alone, so editing source does not re-download.
COPY --chown=tester:tester Cargo.toml Cargo.lock ./
COPY --chown=tester:tester crates/domain/Cargo.toml crates/domain/
COPY --chown=tester:tester crates/fs-adapter/Cargo.toml crates/fs-adapter/
COPY --chown=tester:tester crates/engine/Cargo.toml crates/engine/
COPY --chown=tester:tester crates/verify-log/Cargo.toml crates/verify-log/
COPY --chown=tester:tester crates/cli/Cargo.toml crates/cli/
COPY --chown=tester:tester crates/gui/Cargo.toml crates/gui/
RUN for c in crates/*; do mkdir -p $c/src && touch $c/src/lib.rs && echo 'fn main() {}' > $c/src/main.rs; done \
 && cargo fetch --locked \
 && rm -rf crates/*/src

COPY --chown=tester:tester . .
ENV CARGO_NET_OFFLINE=true
CMD ["sh", "docker/run.sh"]
