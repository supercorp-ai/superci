# ghcr.io/supercorp-ai/superci: a team's dashboard, `superci server`, in a container. Built at each release from that
# release's own programs, one folder for each kind of processor (amd64/superci, arm64/superci) beside this file. Nothing
# is run while it is built, so that one machine makes it for both.
#
#   docker run -e SUPERCI_URL=https://ci.acme.dev -v superci:/data -p 8977:8977 ghcr.io/supercorp-ai/superci
#
# /data is all it keeps: the sign-ins to your clouds, how people sign in, and who is signed in. The container starts as
# root to make that folder its own, and goes on as `nobody`; started as another user (--user), it stays that one.
FROM alpine:3.25
ARG TARGETARCH
COPY ${TARGETARCH}/superci /usr/local/lib/superci/
COPY as-its-user superci start-superci /usr/local/bin/
ENV SUPERCI_HOME=/data
VOLUME /data
EXPOSE 8977
CMD ["start-superci"]
