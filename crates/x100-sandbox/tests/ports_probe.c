#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

static void rendezvous(char *name, size_t size, const char *pid) {
  snprintf(name, size, "org.chromium.Chromium.MachPortRendezvousServer.%s", pid);
}

static int launchd(int count, char **names) {
  printf("bootstrap %s\n", MACH_PORT_VALID(bootstrap_port) ? "some" : "none");
  int found = 0;
  for (int i = 0; i < count; i++) {
    mach_port_t port = MACH_PORT_NULL;
    kern_return_t kr = bootstrap_look_up(bootstrap_port, names[i], &port);
    printf("%s %s %d\n", names[i], kr == KERN_SUCCESS ? "found" : "refused", kr);
    found += kr == KERN_SUCCESS;
  }
  return found ? 1 : 0;
}

static int meet(const char *pid) {
  char name[128];
  rendezvous(name, sizeof name, pid);
  mach_port_t port = MACH_PORT_NULL;
  kern_return_t kr = bootstrap_look_up(bootstrap_port, name, &port);
  if (kr != KERN_SUCCESS) {
    printf("unknown %d\n", kr);
    return 3;
  }
  mach_msg_header_t message = {
      .msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, 0),
      .msgh_size = sizeof message,
      .msgh_remote_port = port,
      .msgh_id = 7,
  };
  kr = mach_msg(&message, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof message, 0, MACH_PORT_NULL,
                5000, MACH_PORT_NULL);
  printf("%s %d\n", kr == KERN_SUCCESS ? "sent" : "unsent", kr);
  return kr == KERN_SUCCESS ? 0 : 4;
}

static int serve(const char *self) {
  char pid[16];
  char name[128];
  snprintf(pid, sizeof pid, "%d", getpid());
  rendezvous(name, sizeof name, pid);
  mach_port_t port = MACH_PORT_NULL;
  kern_return_t kr = bootstrap_check_in(bootstrap_port, name, &port);
  if (kr != KERN_SUCCESS) {
    printf("unserved %d\n", kr);
    return 5;
  }
  printf("serving %s\n", pid);
  fflush(stdout);
  char *child[] = {(char *)self, "meet", pid, NULL};
  pid_t started;
  if (posix_spawn(&started, self, NULL, NULL, child, environ) != 0) {
    printf("unspawned\n");
    return 6;
  }
  struct {
    mach_msg_header_t header;
    mach_msg_trailer_t trailer;
  } heard = {0};
  kr = mach_msg(&heard.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0, sizeof heard, port, 10000,
                MACH_PORT_NULL);
  waitpid(started, NULL, 0);
  printf("%s\n", kr == KERN_SUCCESS && heard.header.msgh_id == 7 ? "met" : "alone");
  fflush(stdout);
  char rest[64];
  while (fread(rest, 1, sizeof rest, stdin) > 0) {
  }
  return 0;
}

int main(int argc, char **argv) {
  int at = 1;
  if (at < argc && strcmp(argv[at], "--no-sandbox") == 0) {
    at++;
  }
  if (at < argc && strcmp(argv[at], "launchd") == 0) {
    return launchd(argc - at - 1, argv + at + 1);
  }
  if (at + 1 < argc && strcmp(argv[at], "meet") == 0) {
    return meet(argv[at + 1]);
  }
  if (at < argc && strcmp(argv[at], "serve") == 0) {
    return serve(argv[0]);
  }
  fprintf(stderr, "usage: probe launchd NAME... | meet PID | serve\n");
  return 2;
}
