// @variants none elided naive_plain naive naive_atomic
//
// #699, W-7: what reference counting costs on one workload. The workload is
// a Map<Int, Int> as an ordered tree of counted nodes (the lowering proposed
// for Map and Set), used the way a program would: build it by inserting
// N keys through a `mut` parameter, look every key up through a read
// parameter, fold over it recursively, and release it.
//
// The compiler would emit the count operations inline; here clang turns this
// C into the IR, once per variant (build.rs passes -DV_<variant>):
//
//   none          no counts at all: the floor (the tree is freed by a walk)
//   elided        what an ownership pass emits: a read parameter or a
//                 borrowed cursor takes no count; a mutation tests count == 1
//                 (one load and compare per node on the insert path)
//   naive_plain   a count pair on every copy of a reference into a local or a
//                 read argument, with plain counts and no SHARED test
//   naive         the same with the SHARED-bit test the design uses
//                 (counts.ll): load, test the sign, plain or atomic
//   naive_atomic  the same pairs, every one atomic, as if everything had
//                 crossed tasks (the upper bound)
//
// The insert path borrows its cursor in every variant: retaining it would
// make the count two and force a copy of every node it passes.

#include <stdint.h>
#include <stdlib.h>

#define CAT2(a, b) a##_##b
#define CAT(a, b) CAT2(a, b)
#define FN(name) CAT(name, VARIANT)

typedef struct Node {
    int64_t rc; // top bit SHARED, as in counts.ll
    int64_t key;
    int64_t val;
    struct Node *l, *r;
} Node;

#define SHARED ((int64_t)1 << 63)
#define COUNT_MASK (~SHARED)
#define rare(x) __builtin_expect(!!(x), 0)

static inline void retain_bit(Node *n) {
    int64_t rc = __atomic_load_n(&n->rc, __ATOMIC_RELAXED);
    if (rare(rc < 0)) __atomic_fetch_add(&n->rc, 1, __ATOMIC_RELAXED);
    else n->rc = rc + 1;
}

static void release_tree(Node *n);

// Release when the count cannot reach zero here (a pair's second half).
static inline void unretain_bit(Node *n) {
    int64_t rc = __atomic_load_n(&n->rc, __ATOMIC_RELAXED);
    if (rare(rc < 0)) {
        if (((__atomic_fetch_sub(&n->rc, 1, __ATOMIC_RELEASE)) & COUNT_MASK) == 1) {
            __atomic_thread_fence(__ATOMIC_ACQUIRE);
            release_tree(n);
        }
    } else if (rc == 1) release_tree(n);
    else n->rc = rc - 1;
}

#if defined(V_none)
#define RETAIN(n) ((void)0)
#define RELEASE(n) ((void)0)
#define UNIQUE(n) 1
#elif defined(V_elided)
#define RETAIN(n) ((void)0)
#define RELEASE(n) ((void)0)
#define UNIQUE(n) ((__atomic_load_n(&(n)->rc, __ATOMIC_ACQUIRE) & COUNT_MASK) == 1)
#elif defined(V_naive_plain)
#define RETAIN(n) ((n)->rc++)
#define RELEASE(n) do { if (--(n)->rc == 0) release_tree(n); } while (0)
#define UNIQUE(n) ((n)->rc == 1)
#elif defined(V_naive)
#define RETAIN(n) retain_bit(n)
#define RELEASE(n) unretain_bit(n)
#define UNIQUE(n) ((__atomic_load_n(&(n)->rc, __ATOMIC_ACQUIRE) & COUNT_MASK) == 1)
#elif defined(V_naive_atomic)
#define RETAIN(n) __atomic_fetch_add(&(n)->rc, 1, __ATOMIC_RELAXED)
#define RELEASE(n) do { if (__atomic_fetch_sub(&(n)->rc, 1, __ATOMIC_ACQ_REL) == 1) release_tree(n); } while (0)
#define UNIQUE(n) (__atomic_load_n(&(n)->rc, __ATOMIC_ACQUIRE) == 1)
#else
#error "no variant"
#endif

// The last owner went: release the children, free the node. Every variant
// frees the same way, so the "none" floor includes the frees.
static void release_tree(Node *n) {
    while (n) {
        Node *l = n->l, *r = n->r;
        free(n);
        if (l) {
#if defined(V_none) || defined(V_elided)
            release_tree(l);
#else
            if (--l->rc == 0 || (l->rc & COUNT_MASK) == 0) release_tree(l);
#endif
        }
        if (!r) return;
#if defined(V_none) || defined(V_elided)
        n = r;
#else
        if (--r->rc != 0 && (r->rc & COUNT_MASK) != 0) return;
        n = r;
#endif
    }
}

static Node *node_new(int64_t k, int64_t v) {
    Node *n = malloc(sizeof *n);
    n->rc = 1;
    n->key = k;
    n->val = v;
    n->l = n->r = 0;
    return n;
}

static uint64_t next_key(uint64_t *s) {
    uint64_t x = *s;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *s = x;
    return x;
}

// m.insert(k, v) with `mut m`: in place along a path of unique nodes; a
// shared node is copied first (its children gain an owner).
static void insert(Node **slot, int64_t k, int64_t v) {
    for (;;) {
        Node *n = *slot;
        if (!n) {
            *slot = node_new(k, v);
            return;
        }
        if (rare(!UNIQUE(n))) {
            Node *c = node_new(n->key, n->val);
            c->l = n->l;
            c->r = n->r;
            if (c->l) RETAIN(c->l);
            if (c->r) RETAIN(c->r);
            RELEASE(n);
            *slot = c;
            n = c;
        }
        if (k < n->key) slot = &n->l;
        else if (k > n->key) slot = &n->r;
        else {
            n->val = v;
            return;
        }
    }
}

// m.get(k) with a read `m`. A naive backend retains each node it binds to
// the cursor and releases the previous one.
static int64_t get(Node *m, int64_t k) {
    Node *n = m;
    if (n) RETAIN(n);
    while (n) {
        Node *next;
        if (k < n->key) next = n->l;
        else if (k > n->key) next = n->r;
        else {
            int64_t v = n->val;
            RELEASE(n);
            return v;
        }
        if (next) RETAIN(next);
        RELEASE(n);
        n = next;
    }
    return -1;
}

// fold with a read parameter: a naive backend retains each argument.
static int64_t fold(Node *n) {
    if (!n) return 0;
    int64_t s = n->val;
    Node *l = n->l, *r = n->r;
    if (l) {
        RETAIN(l);
        s += fold(l);
        RELEASE(l);
    }
    if (r) {
        RETAIN(r);
        s += fold(r);
        RELEASE(r);
    }
    return s;
}

Node *FN(rc_build)(int64_t n, uint64_t seed) {
    Node *m = 0;
    uint64_t s = seed;
    for (int64_t i = 0; i < n; i++) {
        int64_t k = (int64_t)(next_key(&s) >> 1);
        insert(&m, k, i);
    }
    return m;
}

int64_t FN(rc_lookup)(Node *m, int64_t n, uint64_t seed) {
    uint64_t s = seed;
    int64_t sum = 0;
    for (int64_t i = 0; i < n; i++) {
        int64_t k = (int64_t)(next_key(&s) >> 1);
        sum += get(m, k);
    }
    return sum;
}

int64_t FN(rc_fold)(Node *m) {
    return fold(m);
}

void FN(rc_free)(Node *m) {
    if (m) release_tree(m);
}
