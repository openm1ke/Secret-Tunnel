"""Read or atomically add an opaque, SSH-wrapped Drive key. No replacement."""
import os
import pathlib
import stat
import sys
import tempfile


def directory():
    root = pathlib.Path(os.environ["HOME"])
    if not root.is_absolute() or root == root.parent:
        raise ValueError()
    return root / ".config" / "secret-tunnel"


def transfer(data):
    folder = directory()
    target = folder / "drive-key-v1.json"
    if not data:
        try:
            target.lstat()
        except FileNotFoundError:
            return b"none"
    for parent in (folder.parent.parent, folder.parent, folder):
        st = parent.lstat()
        if (not stat.S_ISDIR(st.st_mode) or st.st_uid not in (0, os.geteuid())
                or st.st_mode & 0o022):
            raise ValueError()
    if data:
        if len(data) > 2048:
            raise ValueError()
        with tempfile.NamedTemporaryFile(dir=folder) as temp:
            temp.write(data)
            temp.flush()
            os.fsync(temp.fileno())
            try:
                os.link(temp.name, target)
            except FileExistsError:
                pass
        fd = os.open(folder, os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    fd = os.open(target, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as src:
        st = os.fstat(fd)
        if (st.st_uid != os.geteuid() or not stat.S_ISREG(st.st_mode)
                or st.st_mode & 0o077 or not 1 <= st.st_size <= 2048):
            raise ValueError()
        value = src.read(2049)
        if len(value) != st.st_size or value == b"none":
            raise ValueError()
        return value


if __name__ == "__main__":
    os.umask(0o077)
    try:
        sys.stdout.buffer.write(transfer(sys.stdin.buffer.read(2049)))
    except (OSError, ValueError, KeyError):
        sys.exit(1)
