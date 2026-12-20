// Standalone Wine-side service. Receives only ET5P frames on stdin.
#define WIN32_LEAN_AND_MEAN
#include "protocol.h"
#include <windows.h>

typedef struct {
  HANDLE inbox, reply;
  DWORD channel;
  int connected, kind, requested;
} Port;
enum { SERVICE, DISCOVERY, MARKER };
#define PIPE "\\\\.\\pipe\\"
static Port ports[11];
static uint8_t input[16384];

static uint32_t serial;

static int send_bytes(HANDLE h, const void *data, DWORD len) {
  DWORD written = 0;
  return WriteFile(h, data, len, &written, NULL) && written == len;
}
static int setup(Port *p, const char *name, int kind) {
  p->kind = kind;
  p->inbox = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX,
                              PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE |
                                  PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                              8, 16384, 16384, 1000, NULL);
  return p->inbox != INVALID_HANDLE_VALUE;
}
static void reset(Port *p) {
  if (p->reply)
    CloseHandle(p->reply);
  p->reply = NULL;
  p->channel = 0;
  p->requested = 0;
  p->connected = 0;
  DisconnectNamedPipe(p->inbox);
}
static int register_client(Port *p, DWORD n) {
  if (n < 6 || n > sizeof(input))
    return 0;
  uint32_t channel = get32(input);
  if (channel < 10001 || channel > 10004)
    return 0;
  const char prefix[] = "client_streamengineservices_";
  char dest[256] = PIPE;
  uint32_t i = 4;
  while (i < n && input[i]) {
    uint8_t c = input[i];
    if (i >= 240 || !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') ||
                      (c >= 'A' && c <= 'Z') || c == '_' || c == '-'))
      return 0;
    ++i;
  }
  if (i == n || i - 4 < sizeof(prefix) - 1 ||
      memcmp(input + 4, prefix, sizeof(prefix) - 1))
    return 0;
  memcpy(dest + sizeof(PIPE) - 1, input + 4, i - 4);
  HANDLE h = CreateFileA(dest, GENERIC_WRITE, 0, NULL, OPEN_EXISTING,
                         SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, NULL);
  if (h == INVALID_HANDLE_VALUE)
    return 0;
  DWORD mode = PIPE_NOWAIT;
  if (!SetNamedPipeHandleState(h, &mode, NULL, NULL)) {
    CloseHandle(h);
    return 0;
  }
  p->reply = h;
  p->channel = channel;
  const uint32_t ok = 1;
  return send_bytes(h, &ok, sizeof(ok));
}

static int process(Port *p, DWORD n) {
  if (p->kind == MARKER)
    return 1;
  if (p->kind == DISCOVERY) {
    if (n != 4)
      return 0;
    uint8_t catalog[520] = {0};
    put32(catalog, 1);
    put32(catalog + 4, 1);
    memcpy(catalog + 8, "127.0.0.1", 10);
    return send_bytes(p->inbox, catalog, sizeof(catalog));
  }
  if (!p->reply)
    return register_client(p, n);
  DWORD off = 0;
  while (n - off >= 12) {
    uint32_t len = get32(input + off + 4);
    if (len > n - off - 12)
      return 0;
    uint32_t seq, op;
    if (!unpack(input + off, len + 12, &seq, &op))
      return 0;
    Frame f;
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    if (!respond(&f, seq, op, w > 0 ? w : 1920, h > 0 ? h : 1080))
      return 0;
    if (!send_bytes(p->reply, f.bytes, f.used))
      return 0;
    if (op == 4 || op == 6)
      p->requested = op == 4;
    off += 12 + len;
  }
  return off == n;
}
static int service(Port *p) {
  if (!p->connected) {
    if (!ConnectNamedPipe(p->inbox, NULL)) {
      DWORD err = GetLastError();
      if (err == ERROR_PIPE_LISTENING)
        return 1;
      if (err != ERROR_PIPE_CONNECTED)
        return 0;
    }
    p->connected = 1;
  }
  for (unsigned i = 0; i < 8; i++) {
    DWORD got = 0;
    if (!ReadFile(p->inbox, input, sizeof(input), &got, NULL)) {
      if (GetLastError() == ERROR_NO_DATA)
        break;
      return 0;
    }
    if (!got || !process(p, got))
      return 0;
  }

  return 1;
}

static int run(void) {
  if (!setup(&ports[0], PIPE "ETDefaultPIPE", DISCOVERY) ||
      !setup(&ports[1], PIPE "TOBII-127.0.0.1", MARKER) ||
      !setup(&ports[2], PIPE "TOBIIPRP-IS5FF-000000000001", MARKER))
    return 2;
  for (unsigned i = 3; i < 11; i++)
    if (!setup(&ports[i], PIPE "streamengineservices", SERVICE))
      return 2;
  HANDLE source = GetStdHandle(STD_INPUT_HANDLE);
  for (;;) {
    Motion m;
    DWORD used = 0;
    while (used < sizeof(m)) {
      DWORD n = 0;
      BOOL ok = ReadFile(source, (char *)&m + used, sizeof(m) - used, &n, NULL);
      if (!ok || !n)
        return used || (!ok && GetLastError() != ERROR_BROKEN_PIPE) ? 3 : 0;
      used += n;
    }
    if (memcmp(m.magic, "ET5P", 4) || m.valid > 1)
      return 4;
    int active = 0;
    for (unsigned i = 0; i < 11; i++) {
      Port *p = &ports[i];
      if (!service(p))
        reset(p);
      active |= p->requested;
    }
    if (active) {
      Frame f;
      movement(&f, ++serial, GetTickCount64() * 1000, &m);
      for (unsigned i = 3; i < 11; i++) {
        Port *p = &ports[i];
        if (p->channel == 10002 && !send_bytes(p->reply, f.bytes, f.used))
          reset(p);
      }
    }
  }
}
void entry(void) {
  int rc = run();
  if (rc) {
    const char msg[] =
        "ET5 Wine adapter failed (pipe setup, input or framing).\n";
    send_bytes(GetStdHandle(STD_ERROR_HANDLE), msg, sizeof(msg) - 1);
  }
  ExitProcess(rc);
}
