# GitHub's own small image, what its `ubuntu-slim` runners are, with what a job is taken with in it: GitHub's runner and
# the user its jobs run as. GITHUB is the image built from the files GitHub publishes of it (actions/runner-images,
# images/ubuntu-slim). One layer, so that it can be read a piece at a time as the full image is (see ../squash.py).
ARG GITHUB
FROM ghcr.io/actions/actions-runner:latest AS runner
FROM ${GITHUB} AS made
COPY --from=runner --chown=1001:1001 /home/runner/ /opt/superci-runner/
RUN set -e; \
  useradd --create-home --uid 1001 --shell /bin/bash --groups sudo,docker runner; \
  echo 'runner ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/runner; chmod 440 /etc/sudoers.d/runner; \
  echo 'root ALL=(ALL:ALL) NOPASSWD:ALL' > /etc/sudoers.d/root; chmod 440 /etc/sudoers.d/root; \
  cp -a /opt/superci-runner/. /home/runner/; rm -rf /opt/superci-runner; \
  chown -R 1001:1001 /home/runner /opt/hostedtoolcache; \
  test -x /home/runner/run.sh; \
  rm -rf /var/lib/apt/lists/* /tmp/* /var/tmp/*; mkdir -p /srv; date -u +%FT%TZ > /etc/superci-image

FROM scratch
ARG SETUP
LABEL dev.superci.slim=${SETUP}
COPY --from=made / /
# (What GitHub's own sets a job's programs is in /etc/environment, as in the full image: SuperCI gives them that.)
ENV PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin LANG=C.UTF-8 RUNNER_ALLOW_RUNASROOT=1
WORKDIR /home/runner
