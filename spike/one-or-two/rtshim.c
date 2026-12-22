// The runtime names nine symbols of the program it is linked with. For the
// JIT paths the runtime is a dylib loaded before the program exists, so this
// file defines them and the driver fills them in from the program's own.
#include <stdint.h>
#include <string.h>

const char *agl_locs[1 << 20];
int64_t agl_calls_limit, agl_stack_bytes, agl_heap_bytes, agl_seed;
uint8_t agl_simulated;
const char *agl_trace_path;

static int32_t (*program_main)(void);
static void (*release_globals)(void);

int32_t agl_program_main(void) { return program_main(); }
void agl_release_globals(void) { release_globals(); }

// `at` holds the addresses of the program's symbols, in this order.
int oot_bind(void **at, uint64_t locs) {
  if (locs > sizeof agl_locs / sizeof *agl_locs) return 1;
  program_main = (int32_t (*)(void))at[0];
  release_globals = (void (*)(void))at[1];
  memcpy(agl_locs, at[2], locs * sizeof *agl_locs);
  agl_calls_limit = *(int64_t *)at[3];
  agl_stack_bytes = *(int64_t *)at[4];
  agl_heap_bytes = *(int64_t *)at[5];
  agl_seed = *(int64_t *)at[6];
  agl_simulated = *(uint8_t *)at[7];
  agl_trace_path = *(const char **)at[8];
  return 0;
}
