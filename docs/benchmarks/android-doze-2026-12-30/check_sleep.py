"""Check the transition log from VpnSleepTest.guardedWake."""
import sys
from pathlib import Path


def check(path):
    failed_at = None
    paused = False
    woke = False
    ready = False
    for line in Path(path).read_text().splitlines():
        stamp, screen, idle, ssh, forwarding, _, phase = line.split(maxsplit=6)
        if screen == "false" and idle == "true" and ssh == "false":
            if failed_at is None:
                failed_at = int(stamp)
            if forwarding == "false" and phase == "Восстановление":
                if not paused and int(stamp) - failed_at > 3000:
                    raise ValueError("late recovery state")
                paused = True
            elif paused:
                raise ValueError("lost recovery state during Doze")
        elif paused and screen == "false" and idle == "true":
            raise ValueError("unexpected SSH restart during Doze")
        if paused and screen == "true" and idle == "false":
            woke = True
        ready = ssh == forwarding == "true" and phase == "Работает"
    if not (paused and woke and ready):
        raise ValueError("missing guarded pause, wake or final forwarding")


if __name__ == "__main__":
    check(sys.argv[1])
