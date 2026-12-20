# A SuperCI machine as `superci-layers setup` finds one: Ubuntu 26.04 with systemd as its first process, and Docker
# and containerd from Docker's own packages (the versions as build arguments), started by systemd. Run privileged.
# (binfmt_misc left alone: it is the host's, and systemd-binfmt booting here emptied it, so a Mac's x64 job VM ran
# no x64 program from then on.)
# (Through Google's mirror of Docker Hub, as the tests' other images: Docker Hub refuses anonymous pulls at times.)
ARG IMAGES=mirror.gcr.io/library
FROM ${IMAGES}/ubuntu:26.04
ARG DOCKER=5:29.4.2-1~ubuntu.26.04~resolute
ARG CONTAINERD=2.3.6-1~ubuntu.26.04~resolute
# (Ubuntu's packages from the first of several mirrors that answers: see apt-mirrors.sh.)
COPY apt-mirrors.sh /tmp/
# (Every download tried again where it fails midway: Docker's packages have no second mirror.)
RUN echo 'Acquire::Retries "5";' > /etc/apt/apt.conf.d/80-retries && sh /tmp/apt-mirrors.sh && apt-get update -qq && apt-get install -y -qq systemd systemd-sysv ca-certificates curl iptables jq erofs-utils e2fsprogs util-linux python3-minimal >/dev/null \
 && install -m 0755 -d /etc/apt/keyrings && curl -fsSL --retry 5 --retry-all-errors https://download.docker.com/linux/ubuntu/gpg -o /etc/apt/keyrings/docker.asc \
 && echo "deb [signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu resolute stable" > /etc/apt/sources.list.d/docker.list \
 && apt-get update -qq && apt-get install -y -qq --allow-downgrades "docker-ce=$DOCKER" "docker-ce-cli=$DOCKER" "containerd.io=$CONTAINERD" >/dev/null \
 && rm -rf /var/lib/apt/lists/* \
 && systemctl enable docker containerd >/dev/null 2>&1 \
 && for u in systemd-resolved systemd-timesyncd getty@tty1 console-getty systemd-binfmt proc-sys-fs-binfmt_misc.automount proc-sys-fs-binfmt_misc.mount; do systemctl mask $u >/dev/null 2>&1 || true; done
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/sbin/init"]
