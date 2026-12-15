# SPDX-License-Identifier: MIT OR Apache-2.0
# fdpass.py send <file> <name>: opens <file> with O_PATH and gives the descriptor to the first process that connects to the abstract unix
#   socket <name>, then waits for it to close.
# fdpass.py recv <name> <args...>: takes the descriptor and executes it with execveat(fd, "", AT_EMPTY_PATH).
# fdpass.py keep <file> <seconds> <args...>: opens <file> with O_PATH, waits, then executes the descriptor (an entry removed meanwhile).
import ctypes, os, socket, sys, time
libc = ctypes.CDLL(None, use_errno=True)
def execfd(fd, args):
    argv = (ctypes.c_char_p * (len(args) + 2))(b'helper', *[a.encode() for a in args], None)
    envp = (ctypes.c_char_p * 1)(None)
    libc.syscall(322, fd, b'', argv, envp, 0x1000)       # execveat(fd, "", argv, envp, AT_EMPTY_PATH)
    print('execveat:', os.strerror(ctypes.get_errno()), flush=True)
    sys.exit(126)
mode = sys.argv[1]
if mode == 'send':
    fd = os.open(sys.argv[2], os.O_PATH)
    s = socket.socket(socket.AF_UNIX); s.bind('\0' + sys.argv[3]); s.listen(1)
    print('sender: O_PATH open, waiting', flush=True)
    c, _ = s.accept(); socket.send_fds(c, [b'x'], [fd]); c.recv(1); print('sender: done', flush=True)
elif mode == 'recv':
    for _ in range(50):
        try:
            s = socket.socket(socket.AF_UNIX); s.connect('\0' + sys.argv[2]); break
        except OSError:
            time.sleep(0.1)
    _, fds, _, _ = socket.recv_fds(s, 1, 1)
    print('receiver: got fd', fds, 'uid', os.getuid(), flush=True)
    execfd(fds[0], sys.argv[3:])
elif mode == 'keep':
    fd = os.open(sys.argv[2], os.O_PATH)
    print('keeper: O_PATH open', flush=True)
    time.sleep(float(sys.argv[3]))
    execfd(fd, sys.argv[4:])
