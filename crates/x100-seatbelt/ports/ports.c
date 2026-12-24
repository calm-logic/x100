#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <string.h>

static const char rendezvous[] = "org.chromium.Chromium.MachPortRendezvousServer.";

static int is_rendezvous(const char *name) {
  return strncmp(name, rendezvous, sizeof rendezvous - 1) == 0;
}

static kern_return_t check_in(mach_port_t bootstrap, const name_t name, mach_port_t *port) {
  if (!is_rendezvous(name)) {
    return bootstrap_check_in(bootstrap, name, port);
  }
  mach_port_t task = mach_task_self();
  mach_port_t made = MACH_PORT_NULL;
  kern_return_t kr = mach_port_allocate(task, MACH_PORT_RIGHT_RECEIVE, &made);
  if (kr != KERN_SUCCESS) {
    return kr;
  }
  kr = mach_port_insert_right(task, made, made, MACH_MSG_TYPE_MAKE_SEND);
  if (kr == KERN_SUCCESS) {
    mach_port_t registered[1] = {made};
    kr = mach_ports_register(task, registered, 1);
    mach_port_deallocate(task, made);
  }
  if (kr != KERN_SUCCESS) {
    mach_port_mod_refs(task, made, MACH_PORT_RIGHT_RECEIVE, -1);
    return kr;
  }
  *port = made;
  return KERN_SUCCESS;
}

static kern_return_t look_up(mach_port_t bootstrap, const name_t name, mach_port_t *port) {
  if (!is_rendezvous(name)) {
    return bootstrap_look_up(bootstrap, name, port);
  }
  mach_port_t task = mach_task_self();
  mach_port_array_t registered = NULL;
  mach_msg_type_number_t count = 0;
  kern_return_t kr = mach_ports_lookup(task, &registered, &count);
  if (kr != KERN_SUCCESS) {
    return kr;
  }
  mach_port_t found = count > 0 ? registered[0] : MACH_PORT_NULL;
  for (mach_msg_type_number_t i = 1; i < count; i++) {
    if (MACH_PORT_VALID(registered[i])) {
      mach_port_deallocate(task, registered[i]);
    }
  }
  vm_deallocate(task, (vm_address_t)registered, count * sizeof *registered);
  if (!MACH_PORT_VALID(found)) {
    return BOOTSTRAP_UNKNOWN_SERVICE;
  }
  *port = found;
  return KERN_SUCCESS;
}

__attribute__((used, section("__DATA,__interpose"))) static const struct {
  const void *with;
  const void *instead;
} interposed[] = {
    {(const void *)check_in, (const void *)bootstrap_check_in},
    {(const void *)look_up, (const void *)bootstrap_look_up},
};
