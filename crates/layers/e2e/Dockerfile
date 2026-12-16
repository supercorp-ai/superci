# Docker on Ubuntu 26.04 as SuperCI's machines have it (the versions as build arguments), to run docker.sh in.
# (Through Google's mirror of Docker Hub, as the tests' other images: Docker Hub refuses anonymous pulls at times.)
ARG IMAGES=mirror.gcr.io/library
FROM ${IMAGES}/ubuntu:26.04
ARG DOCKER=5:29.4.2-1~ubuntu.26.04~resolute
ARG CONTAINERD=2.3.6-1~ubuntu.26.04~resolute
# (Ubuntu's packages from the first of several mirrors that answers: see apt-mirrors.sh.)
COPY apt-mirrors.sh /tmp/
# (Every download tried again where it fails midway: Docker's packages have no second mirror.)
RUN echo 'Acquire::Retries "5";' > /etc/apt/apt.conf.d/80-retries && sh /tmp/apt-mirrors.sh && apt-get update -qq && apt-get install -y -qq ca-certificates curl iptables jq erofs-utils python3-minimal >/dev/null \
 && install -m 0755 -d /etc/apt/keyrings && curl -fsSL --retry 5 --retry-all-errors https://download.docker.com/linux/ubuntu/gpg -o /etc/apt/keyrings/docker.asc \
 && echo "deb [signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu resolute stable" > /etc/apt/sources.list.d/docker.list \
 && apt-get update -qq && apt-get install -y -qq --allow-downgrades "docker-ce=$DOCKER" "docker-ce-cli=$DOCKER" "containerd.io=$CONTAINERD" docker-buildx-plugin \
 && rm -rf /var/lib/apt/lists/*
COPY docker.sh bucket.py /
ENTRYPOINT ["bash", "/docker.sh"]
