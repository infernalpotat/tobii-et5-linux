// Little-endian x86-64 only. All sizes are bytes.
#pragma once
#include <stdint.h>
#include <string.h>

typedef struct {
  char magic[4];
  uint32_t valid;
  float x, y, z, yaw, roll;
} Motion;
_Static_assert(sizeof(Motion) == 28, "motion layout");

static inline uint32_t get32(const void *p) {
  uint32_t v;
  memcpy(&v, p, 4);
  return v;
}
static inline uint16_t get16(const void *p) {
  uint16_t v;
  memcpy(&v, p, 2);
  return v;
}
static inline void put32(void *p, uint32_t v) { memcpy(p, &v, 4); }
static inline void put16(void *p, uint16_t v) { memcpy(p, &v, 2); }

// Locate a scalar in a FlatBuffers table, allowing a deduplicated vtable after
// it.
static inline int scalar(const uint8_t *buf, uint32_t len, uint32_t table,
                         uint16_t index, uint32_t width, uint32_t *out) {
  if (len < 4 || table > len - 4)
    return 0;
  int64_t vt = (int64_t)table - (int32_t)get32(buf + table);
  if (vt < 0 || vt > len - 4)
    return 0;
  uint16_t vs = get16(buf + vt), size = get16(buf + vt + 2);
  if (vs < 4 || vs > len - vt || size < 4 || size > len - table)
    return 0;
  uint32_t field = 4 + 2 * index;
  uint16_t off = (field + 2 <= vs) ? get16(buf + vt + field) : 0;
  if (off == 0) {
    *out = 0;
    return 1;
  }
  if (off < 4 || off + width > size)
    return 0;
  *out = width == 1 ? buf[table + off] : get32(buf + table + off);
  return 1;
}

static inline int unpack(const uint8_t *data, uint32_t n, uint32_t *seq,
                         uint32_t *type) {
  if (n < 16 || memcmp(data, "sesp", 4) != 0 || get32(data + 4) != n - 12 ||
      get32(data + 8) != (get32(data) ^ (n - 12)))
    return 0;
  const uint8_t *b = data + 12;
  uint32_t root = get32(b);
  return scalar(b, n - 12, root, 0, 4, seq) &&
         scalar(b, n - 12, root, 1, 1, type);
}

// Each table has a private vtable and four-byte slots, including small scalars.
// All callers use fixed schemas and literal strings, bounded below 512 bytes.
typedef struct {
  uint8_t bytes[512];
  uint32_t used;
} Frame;
static inline uint32_t table(Frame *f, uint32_t fields) {
  uint32_t v = f->used, header = 4 + fields * 2, size = 4 + fields * 4;
  uint32_t obj = (v + header + 3) & ~3U;
  put16(f->bytes + v, header);
  put16(f->bytes + v + 2, size);
  for (uint32_t i = 0; i < fields; i++)
    put16(f->bytes + v + 4 + 2 * i, 4 + 4 * i);
  put32(f->bytes + obj, obj - v);
  f->used = obj + size;
  return obj;
}
static inline void ref(Frame *f, uint32_t slot, uint32_t dest) {
  put32(f->bytes + slot, dest - slot);
}
static inline void text_field(Frame *f, uint32_t slot, const char *s) {
  uint32_t size = (uint32_t)strlen(s);
  ref(f, slot, f->used);
  put32(f->bytes + f->used, size);
  memcpy(f->bytes + f->used + 4, s, size);
  f->used = (f->used + size + 8) & ~3U;
}
static inline uint32_t begin_frame(Frame *f, uint32_t seq, uint8_t type,
                                   uint32_t fields) {
  memset(f, 0, sizeof(*f));
  memcpy(f->bytes, "sesp", 4);
  f->used = 16;
  uint32_t root = table(f, 3);
  ref(f, 12, root);
  put32(f->bytes + root + 4, seq);
  f->bytes[root + 8] = type;
  uint32_t inner = table(f, fields);
  ref(f, root + 12, inner);
  return inner + 4;
}
static inline void finish(Frame *f) {
  put32(f->bytes + 4, f->used - 12);
  put32(f->bytes + 8, get32(f->bytes) ^ (f->used - 12));
}
static inline int respond(Frame *f, uint32_t seq, uint32_t request,
                          uint32_t width, uint32_t height) {
  uint32_t p;
  switch (request) {
  case 2:
    p = begin_frame(f, seq, 3, 16);
    for (unsigned i = 1; i < 16; i++)
      f->bytes[p + i * 4] = 1;
    break;
  case 9:
    p = begin_frame(f, seq, 10, 4);
    text_field(f, p + 4, "DISPLAY\\DEFAULT_MONITOR");
    put32(f->bytes + p + 8, width);
    put32(f->bytes + p + 12, height);
    break;
  case 11: {
    p = begin_frame(f, seq, 12, 1);
    ref(f, p, f->used);
    put32(f->bytes + f->used, 1);
    f->used += 8;
    uint32_t slot = f->used - 4;
    uint32_t device = table(f, 7);
    ref(f, slot, device);
    const char *info[] = {"tobii-ttp://IS5FF-000000000001",
                          "Eye Tracker 5",
                          "IS5_Large_Eyetracker_5",
                          "IS5FF-000000000001",
                          "IS5",
                          "prototype"};
    for (unsigned i = 0; i < 6; i++)
      text_field(f, device + 4 + i * 4, info[i]);
    break;
  }
  case 4:
  case 6:
  case 13:
  case 16:
  case 20:
  case 22:
  case 26:
  case 33:
  case 35:
  case 50:
    begin_frame(f, seq, (uint8_t)(request + 1), 1);
    break;
  default:
    return 0;
  }
  finish(f);
  return 1;
}
static inline void movement(Frame *f, uint32_t sequence, uint64_t micros,
                            const Motion *m) {
  uint8_t *p = f->bytes + begin_frame(f, sequence, 8, 12);
  put32(p, micros >> 32);
  put32(p + 4, (uint32_t)micros);
  const float values[] = {m->x, m->y, 600.f + m->z, 0.f, m->yaw, m->roll};
  memcpy(p + 8, values, sizeof(values));
  put32(p + 32, m->valid);
  // No pitch measurement. Preserve the per-axis validity distinction.
  put32(p + 40, m->valid);
  put32(p + 44, m->valid);
  finish(f);
}
