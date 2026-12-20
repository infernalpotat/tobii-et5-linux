#define WIN32_LEAN_AND_MEAN
#include "protocol.h"
#include <windows.h>
#include <winsock2.h>

// Exercise a real round trip from an independent Wine process.
#define PIPE "\\\\.\\pipe\\"
static uint8_t reply[1024];

static int send_message(HANDLE h, const void *data, DWORD size) {
  DWORD n;
  return WriteFile(h, data, size, &n, NULL) && n == size;
}
static DWORD receive(HANDLE h) {
  DWORD n = 0;
  return ReadFile(h, reply, sizeof(reply), &n, NULL) ? n : 0;
}
static int read_exact(SOCKET s, uint8_t *dst, int size) {
  while (size) {
    int got = recv(s, (char *)dst, size, 0);
    if (got <= 0)
      return 0;
    dst += got;
    size -= got;
  }
  return 1;
}

// Independent TTP client. Check the combined horizontal coordinate actually
// changes.
static int check_gaze(void) {
  WSADATA w;
  if (WSAStartup(MAKEWORD(2, 2), &w))
    return 31;
  SOCKET s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
  struct sockaddr_in a = {0};
  a.sin_family = AF_INET;
  a.sin_port = htons(4455);
  a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
  if (connect(s, (struct sockaddr *)&a, sizeof(a)))
    return 32;
  const uint8_t sub[] = {0,   0, 0, 81, 0, 0,  0, 1, 0,  0, 0, 0, 0, 0, 4,
                         196, 0, 0, 0,  0, 0,  0, 0, 20, 0, 0, 2, 0, 0, 0,
                         4,   0, 0, 5,  0, 23, 0, 0, 0,  4, 0, 0, 0, 0};
  if (send(s, (const char *)sub, sizeof(sub), 0) != sizeof(sub))
    return 33;
  if (!read_exact(s, reply, 24) || reply[3] != 82 || get32(reply + 16) ||
      get32(reply + 20))
    return 34;
  uint8_t first[8] = {0};
  const uint8_t pattern[] = {2, 0, 0, 0, 4,  0,  0, 0, 28, 5, 0, 0,
                             0, 4, 0, 2, 31, 64, 4, 0, 0,  0, 8};
  for (unsigned count = 0; count < 80; count++) {
    if (!read_exact(s, reply, 24) || reply[3] != 83 || reply[14] != 5 ||
        reply[15] != 0)
      return 35;
    unsigned n = ntohl(get32(reply + 20));
    if (n > sizeof(reply) || !read_exact(s, reply, n))
      return 36;
    unsigned i = 0;
    for (; i + sizeof(pattern) + 8 <= n; i++) {
      if (!memcmp(reply + i, pattern, sizeof(pattern)))
        break;
    }
    if (i + sizeof(pattern) + 8 > n)
      return 37;
    const uint8_t *x = reply + i + sizeof(pattern);
    if (count && memcmp(x, first, 8)) {
      closesocket(s);
      WSACleanup();
      return 0;
    }
    memcpy(first, x, 8);
  }
  return 38;
}
static int run(void) {
  DWORD zero = 0, n = 0;
  for (int i = 0; i < 100; i++) {
    if (CallNamedPipeA(PIPE "ETDefaultPIPE", &zero, 4, reply, sizeof(reply), &n,
                       500))
      break;
    Sleep(40);
  }
  if (n != 520 || get32(reply) != 1 || get32(reply + 4) != 1 ||
      memcmp(reply + 8, "127.0.0.1", 10))
    return 10;
  int gaze = check_gaze();
  if (gaze)
    return gaze;
  HANDLE sink = CreateNamedPipeA(
      PIPE "client_streamengineservices_test", PIPE_ACCESS_INBOUND,
      PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT, 1, 4096, 4096, 500,
      NULL);
  if (sink == INVALID_HANDLE_VALUE)
    return 11;
  HANDLE svc =
      CreateFileA(PIPE "streamengineservices", GENERIC_READ | GENERIC_WRITE, 0,
                  NULL, OPEN_EXISTING, 0, NULL);
  if (svc == INVALID_HANDLE_VALUE)
    return 12;
  const char reg[] = "\x12\x27\0\0"
                     "client_streamengineservices_test";
  if (!send_message(svc, reg, sizeof(reg)))
    return 13;
  if (!ConnectNamedPipe(sink, NULL) && GetLastError() != ERROR_PIPE_CONNECTED)
    return 14;
  if (receive(sink) != 4 || get32(reply) != 1)
    return 15;
  const uint32_t ops[] = {2, 9, 11, 4};
  uint32_t id, type;
  for (unsigned i = 0; i < 4; i++) {
    // A separate encoding with the type in the last slot and no options.
    uint8_t request[] = {'s', 'e', 's', 'p', 28, 0, 0,  0, 111, 101,
                         115, 112, 16,  0,   0,  0, 10, 0, 12,  0,
                         4,   0,   8,   0,   0,  0, 0,  0, 12,  0,
                         0,   0,   67,  0,   0,  0, 2,  0, 0,   0};
    request[32] += i;
    request[36] = ops[i];
    if (!send_message(svc, request, sizeof(request)))
      return 16;
    n = receive(sink);
    if (!unpack(reply, n, &id, &type) || id != 67 + i || type != ops[i] + 1)
      return 17 + i;
  }
  uint32_t previous = 0;
  for (unsigned i = 0; i < 120; i++) {
    n = receive(sink);
    if (!unpack(reply, n, &id, &type) || type != 8)
      return 21;
    uint32_t root = get32(reply + 12), offset, valid, yaw;
    const uint8_t *b = reply + 12;
    if (!scalar(b, n - 12, root, 2, 4, &offset))
      return 22;
    uint32_t pose = root + 12 + offset;
    if (!scalar(b, n - 12, pose, 10, 4, &valid) ||
        !scalar(b, n - 12, pose, 6, 4, &yaw))
      return 23;
    if (valid != 1 || !yaw)
      continue;
    if (!previous || previous == yaw) {
      previous = yaw;
      continue;
    }
    {
      Frame stop;
      begin_frame(&stop, 80, 6, 1);
      finish(&stop);
      if (!send_message(svc, stop.bytes, stop.used))
        return 25;
      do {
        n = receive(sink);
        if (!unpack(reply, n, &id, &type))
          return 26;
      } while (type == 8);
      if (type != 7 || id != 80)
        return 27;
      Sleep(150);
      DWORD remaining = 0;
      if (!PeekNamedPipe(sink, NULL, 0, NULL, &remaining, NULL) || remaining)
        return 28;
      Frame restart;
      begin_frame(&restart, 81, 4, 1);
      finish(&restart);
      if (!send_message(svc, restart.bytes, restart.used) ||
          !unpack(reply, receive(sink), &id, &type) || id != 81 || type != 5 ||
          !unpack(reply, receive(sink), &id, &type) || type != 8)
        return 29;
      CloseHandle(svc);
      // The command channel disappears without an explicit stop. The server
      // must promptly close the corresponding data connection.
      for (unsigned j = 0; j < 8; ++j) {
        if (receive(sink) == 0 && GetLastError() == ERROR_BROKEN_PIPE) {
          CloseHandle(sink);
          return 0;
        }
      }
      CloseHandle(sink);
      return 30;
    }
  }
  return 24;
}
void entry(void) { ExitProcess(run()); }
