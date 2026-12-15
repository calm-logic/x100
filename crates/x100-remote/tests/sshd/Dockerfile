FROM bash:3.2
RUN apk add --no-cache coreutils openssh-server perl procps sudo zsh
RUN adduser -D -s /bin/zsh builder \
 && echo 'builder:*' | chpasswd -e \
 && echo 'builder ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/builder \
 && echo 'AcceptEnv *' >>/etc/ssh/sshd_config \
 && mkdir -m 700 /home/builder/.ssh \
 && mkdir -p /home/builder/small /home/builder/brew/bin \
 && printf '#!/bin/sh\necho brewed\n' >/home/builder/brew/bin/brew \
 && chmod +x /home/builder/brew/bin/brew \
 && printf '%s\n' 'echo a line from zshenv' 'echo a warning from zshenv >&2' \
      '[ -e ~/hang ] && sleep 40' \
      '[ -e ~/lie ] && echo "Host key verification failed." >&2 && exit 255' >/home/builder/.zshenv \
 && printf '%s\n' 'echo a line from zprofile' 'echo a warning from zprofile >&2' \
      'export PATH="$HOME/brew/bin:$PATH"' >/home/builder/.zprofile \
 && chown -R builder /home/builder
RUN ln -sf /usr/local/bin/bash /bin/sh
CMD ["/bin/sh", "-c", "ssh-keygen -A && exec /usr/sbin/sshd -D -e"]
