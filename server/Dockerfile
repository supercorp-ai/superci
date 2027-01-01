# ghcr.io/supercorp-ai/superci: a team's dashboard, `superci server`, in a container. Built at each release from that
# release's own programs, one folder for each kind of processor (amd64/superci, arm64/superci) beside this file. Nothing
# is run while it is built, so that one machine makes it for both.
#
#   docker run -e SUPERCI_URL=https://ci.acme.dev -v superci:/data -p 8977:8977 ghcr.io/supercorp-ai/superci
#
# The CI's control plane can be in it too (`compose.yaml` has it with a proxy in front). /data is all it keeps: the sign-ins to
# your clouds, how people sign in, who is signed in, and the control plane with its keys. The container starts as
# root to make that folder its own, and goes on as `nobody`; started as another user (--user), it stays that one.
FROM alpine:3.25
ARG TARGETARCH
COPY ${TARGETARCH}/superci /usr/local/lib/superci/
COPY as-its-user superci start-superci /usr/local/bin/
ENV SUPERCI_HOME=/data
VOLUME /data
EXPOSE 8977
# (Whether it answers at all, so that Docker goes on sending people to it while something is wrong that they can mend there.
# Whether all of it works is at /ready, for whatever watches over your servers.)
HEALTHCHECK --interval=30s --timeout=5s --start-period=40s --start-interval=2s CMD wget -qO /dev/null "http://127.0.0.1:${PORT:-8977}/health" || exit 1
CMD ["start-superci"]
