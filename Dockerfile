# syntax=docker/dockerfile:1.7
#
# ghcr.io/ndnci/translify: the translify command in an image of its own static binary, for
# checking and translating a project's catalogs without installing anything:
#
#   docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/work" ghcr.io/ndnci/translify audit
#
# Multi-platform: docker buildx build --platform linux/amd64,linux/arm64 .
# The build runs on the build machine and cross-compiles, never under emulation: Rust code is
# linked by rust-lld, and the C code of the TLS library (aws-lc) is compiled by zig, which
# carries the C library headers of every target.

ARG RUST_VERSION=1.100

FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-alpine AS build
ARG TARGETARCH
WORKDIR /src
RUN set -eux; \
    case "$TARGETARCH" in \
      amd64) echo x86_64-unknown-linux-musl >/target ;; \
      arm64) echo aarch64-unknown-linux-musl >/target ;; \
      *) echo "unsupported architecture $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    rustup target add "$(cat /target)"; \
    if [ "$(cat /target)" != "$(rustc -vV | sed -n 's/^host: //p')" ]; then apk add --no-cache zig; fi
# The C compiler and archiver of a cross build. cc-rs passes --target=<Rust triple>, which zig
# does not read: zig gets the target in its own form instead.
COPY --chmod=755 <<'SCRIPT' /usr/local/bin/target-cc
#!/bin/sh
for arg; do
    shift
    case "$arg" in --target=*) ;; *) set -- "$@" "$arg" ;; esac
done
exec zig cc -target "$(cut -d- -f1 /target)-linux-musl" "$@"
SCRIPT
COPY --chmod=755 <<'SCRIPT' /usr/local/bin/target-ar
#!/bin/sh
exec zig ar "$@"
SCRIPT
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=translify-target-$TARGETARCH \
    --mount=type=cache,target=/root/.cache/zig,id=translify-zig-$TARGETARCH \
    set -eux; \
    target="$(cat /target)"; \
    if [ "$target" != "$(rustc -vV | sed -n 's/^host: //p')" ]; then \
      triple="$(echo "$target" | tr a-z- A-Z_)"; \
      export "CARGO_TARGET_${triple}_LINKER=rust-lld"; \
      export "CC_$(echo "$target" | tr - _)=/usr/local/bin/target-cc"; \
      export "AR_$(echo "$target" | tr - _)=/usr/local/bin/target-ar"; \
      # zig turns on the undefined behavior sanitizer, whose runtime rust-lld does not link.
      export "CFLAGS_$(echo "$target" | tr - _)=-fno-sanitize=undefined"; \
    fi; \
    cargo build --release --locked --target "$target" -p translify-cli; \
    mkdir -p /out/work; \
    cp "target/$target/release/translify" /out/

FROM scratch
LABEL org.opencontainers.image.title="Translify" \
      org.opencontainers.image.description="Checks, fixes, translates and reviews the translations of a project" \
      org.opencontainers.image.source="https://github.com/ndnci/translify" \
      org.opencontainers.image.documentation="https://ndnci.github.io/translify/guide/installation" \
      org.opencontainers.image.licenses="MIT"
COPY --from=build /out/translify /usr/local/bin/translify
COPY --from=build /out/work /work
COPY LICENSE /usr/share/doc/translify/LICENSE
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/translify"]
CMD ["--help"]
