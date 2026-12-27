FROM lukemathwalker/cargo-chef:latest-rust-1.100.1-trixie AS chef
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS cook
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --locked --recipe-path recipe.json

FROM chef AS typescript
COPY mise.toml ./
COPY scripts/install-typescript.sh scripts/
RUN scripts/install-typescript.sh /typescript

FROM cook AS builder
COPY --from=typescript /typescript /typescript
ENV PATH="/typescript/lib:$PATH"
COPY . .
RUN cargo build --release --locked --bin volans
RUN mkdir /data

# Searched for, not listed: COPY would fail on a file that a revision lacks.
RUN mkdir -p /licenses/crates \
    && find . -path ./target -prune -o -type f \( -name 'LICENSE*' -o -name 'NOTICE*' \) -print \
        | tar -cf - -T - | tar -xf - -C /licenses \
    && cd "$CARGO_HOME"/registry/src/*/ \
    && find . -mindepth 2 -maxdepth 2 -type f \
        \( -iname 'LICEN[CS]E*' -o -iname 'COPYING*' -o -iname 'NOTICE*' -o -iname 'UNLICENSE*' \) -print \
        | tar -cf - -T - | tar -xf - -C /licenses/crates

FROM gcr.io/distroless/cc-debian13:nonroot AS runner

COPY --from=builder --chown=root:root /app/target/release/volans /volans
COPY --from=builder --chown=root:root /licenses /licenses
# A named volume takes its owner from this folder; without it root would own it.
COPY --from=builder --chown=nonroot:nonroot /data /data

LABEL org.opencontainers.image.source=https://github.com/m1sk9/volans

# --no-auth is left out so that running without authentication stays a choice.
ENTRYPOINT ["/volans", "--library", "/library", "--data", "/data"]
