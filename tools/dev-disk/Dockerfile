FROM debian:12-slim AS small
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends \
        ca-certificates curl dropbear-bin openssh-sftp-server openssh-client python3 procps file less nano rsync \
        e2fsprogs dosfstools mtools netcat-openbsd iputils-ping \
    && rm -rf /var/lib/apt/lists/* /var/cache/apt/* /usr/share/doc/* /usr/share/man/* /usr/share/locale/*

RUN sed -i 's/^Components: main$/& non-free-firmware/' /etc/apt/sources.list.d/debian.sources && apt-get update -qq \
    && cd /tmp && apt-get download -qq firmware-iwlwifi && dpkg-deb -x firmware-iwlwifi_*.deb firmware \
    && install -Dm644 -t /lib/firmware firmware/lib/firmware/iwlwifi-7260-17.ucode \
    && rm -rf /tmp/firmware* /var/lib/apt/lists/*

COPY start.sh /etc/osdev/start.sh
COPY osboot /usr/local/sbin/osboot
COPY wifi /usr/local/bin/
COPY profile.sh /etc/profile.d/osdev.sh
RUN ln -s osboot /usr/local/sbin/reboot && ln -s osboot /usr/local/sbin/poweroff \
    && mkdir -p /root/.ssh /etc/dropbear /run && chmod 700 /root/.ssh

FROM small AS full
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends \
        xz-utils tmux git gcc libc6-dev binutils make nasm strace gdb \
        libgtk-3-0 libdbus-1-3 libasound2 alsa-utils apulse libx11-xcb1 libxt6 libxtst6 libpci3 \
        fontconfig fonts-dejavu-core fonts-liberation adwaita-icon-theme gsettings-desktop-schemas \
        libegl1 libgl1 libgles2 libgl1-mesa-dri xwayland openbox x11-utils \
    && echo /usr/lib/x86_64-linux-gnu/apulse > /etc/ld.so.conf.d/apulse.conf && ldconfig \
    && rm -rf /var/lib/apt/lists/* /var/cache/apt/* /usr/share/doc/* /usr/share/man/* /usr/share/locale/*

ARG FIREFOX=162.0.1
RUN url=https://ftp.mozilla.org/pub/firefox/releases/$FIREFOX && name=linux-x86_64/en-US/firefox-$FIREFOX.tar.xz \
    && curl -fsSL -o /tmp/firefox.tar.xz $url/$name \
    && curl -fsSL $url/SHA256SUMS | awk -v name=$name '$2 == name { print $1 "  /tmp/firefox.tar.xz" }' | sha256sum -c \
    && mkdir -p /usr/lib64/firefox && tar -xJf /tmp/firefox.tar.xz -C /usr/lib64/firefox --strip-components=1 \
    && rm /tmp/firefox.tar.xz && ln -s /usr/lib64/firefox/firefox /usr/bin/firefox

ARG RUST
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain $RUST -c rustfmt -c clippy \
        -t x86_64-unknown-none -t x86_64-unknown-linux-gnu \
    && ln -s /opt/cargo/bin/* /usr/local/bin/ && ln -s /opt/rustup /root/.rustup && ln -s /opt/cargo /root/.cargo

COPY boot.cfg options.cfg /boot/
COPY xkb /usr/share/X11/xkb
COPY firefox-prefs.js /usr/lib64/firefox/browser/defaults/preferences/osdev-prefs.js
COPY firefox-policies.json /usr/lib64/firefox/distribution/policies.json
COPY title-buttons.gschema.override /usr/share/glib-2.0/schemas/90_osdev-title-buttons.gschema.override
COPY firefox-on-screen x11 desktop-use /usr/local/bin/
COPY applications/*.desktop /usr/share/applications/
COPY applications/*.svg /usr/share/pixmaps/
RUN glib-compile-schemas /usr/share/glib-2.0/schemas && mkdir -p /src /etc/openal \
    && python3 -c "open('/boot/grubenv', 'wb').write(b'# GRUB Environment Block\\ntries=0\\nrescue=0\\n'.ljust(1024, b'#'))" \
    && echo 'APT::Sandbox::User "root";' > /etc/apt/apt.conf.d/90osdev \
    && printf '[general]\ndrivers = oss\n' > /etc/openal/alsoft.conf
