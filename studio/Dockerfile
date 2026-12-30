# From the root of the repository: docker build -f studio/Dockerfile -t ranvier-studio .
FROM node:24-trixie-slim AS web
WORKDIR /src
COPY crates/ranvier-inspector/openapi crates/ranvier-inspector/openapi
COPY studio/web/package.json studio/web/package-lock.json studio/web/
RUN cd studio/web && npm ci --ignore-scripts --no-audit --no-fund
COPY studio/web studio/web
RUN cd studio/web && npm run build

FROM rust:1.101-slim-trixie AS server
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p ranvier-studio

# No shell, and nobody who may change anything in it.
FROM gcr.io/distroless/cc-debian13:nonroot
LABEL org.opencontainers.image.source=https://github.com/ranvier-rs/ranvier
COPY --from=server /src/target/release/ranvier-studio /ranvier-studio
COPY --from=web /src/studio/web/dist /web
ENV RANVIER_STUDIO_WEB=/web RANVIER_STUDIO_CONFIG=/etc/ranvier-studio/studio.json
EXPOSE 8080
ENTRYPOINT ["/ranvier-studio"]
