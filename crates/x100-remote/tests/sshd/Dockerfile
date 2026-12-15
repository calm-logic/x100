FROM bash:3.2
RUN apk add --no-cache openssh-server perl procps zsh
RUN adduser -D -s /bin/zsh builder \
 && echo 'builder:*' | chpasswd -e \
 && echo 'echo a line from zshenv; echo a warning from zshenv >&2' >/home/builder/.zshenv \
 && mkdir -m 700 /home/builder/.ssh \
 && chown -R builder /home/builder
RUN ln -sf /usr/local/bin/bash /bin/sh
CMD ["/bin/sh", "-c", "ssh-keygen -A && exec /usr/sbin/sshd -D -e"]
