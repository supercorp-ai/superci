# ghcr.io/supercorp-ai/superci-control-plane: a SuperCI control plane on a server of yours (crates/plane-server). Built at
# each release from that release's own program, one folder for each kind of processor (amd64, arm64) beside this file.
# Nothing of another processor's is run while it is built, so that one machine makes it for both.
#
#   docker run -d -e SUPERCI_ADDRESS=https://ci.acme.dev -v superci:/data -p 127.0.0.1:8978:8978 ghcr.io/supercorp-ai/superci-control-plane
#
# (compose.yaml has it with its certificate too.) /data is all it keeps. It is an ordinary user from its start: a folder of
# your own in place of the volume has to be that user's (chown 65534:65534).
FROM --platform=$BUILDPLATFORM alpine:3.25 AS empty
RUN mkdir /empty

FROM alpine:3.25
ARG TARGETARCH
COPY ${TARGETARCH}/superci-control-plane /usr/local/bin/
COPY --from=empty --chown=65534:65534 /empty /data
USER 65534:65534
VOLUME /data
EXPOSE 8978
# (Whether it works, not only that it answers: /ready. A proxy in front goes on sending to it either way.)
HEALTHCHECK --interval=30s --timeout=5s --start-period=40s --start-interval=2s CMD wget -qO /dev/null "http://127.0.0.1:${SUPERCI_LISTEN##*:}/ready" || exit 1
ENV SUPERCI_LISTEN=0.0.0.0:8978
ENTRYPOINT ["superci-control-plane"]
