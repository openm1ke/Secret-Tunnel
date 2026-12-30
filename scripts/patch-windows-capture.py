"""Add trusted shared-handle lifecycle to disposable pinned native sources."""
import argparse
import shutil
from pathlib import Path


def replace(source, old, new, count=1):
    actual = source.count(old)
    if actual != count:
        raise ValueError(f"Upstream capture hook changed ({actual}, expected {count}): {old[:90]}")
    return source.replace(old, new)


def core(root):
    shutil.copyfile(Path(__file__).with_name('native') / 'windows_tcp_batch.h', root / 'st_tcp_batch.h')
    shutil.copyfile(Path(__file__).with_name('native') / 'windows_capture_owner.h', root / 'st_capture_owner.h')
    path = root / 'ProxyBridge.c'
    source = path.read_text(encoding='utf-8-sig')
    source = replace(source, 'DWORD g_current_process_id = 0;',
                     'DWORD g_current_process_id = 0;\n#include "st_capture_owner.h"')
    source = replace(source, '    DWORD recv_fail_streak = 0;',
                     '    DWORD recv_fail_streak = 0;\n    ST_CAPTURE_READER capture_reader = {0};')
    source = replace(source, 'WinDivertRecv(windivert_handle, packet, sizeof(packet), &packet_len, &addr)',
                     'st_capture_recv(&capture_reader, windivert_handle, packet, sizeof(packet), &packet_len, &addr)')
    source = replace(source, '\n    return 0;\n}\n\n// Main on/off switch.',
                     '\n    if (capture_reader.event) CloseHandle(capture_reader.event);\n'
                     '    return 0;\n}\n\n// Main on/off switch.')
    source = replace(source, 'WinDivertOpen(filter, WINDIVERT_LAYER_NETWORK, priority, 0)',
                     'st_capture_open(filter, WINDIVERT_LAYER_NETWORK, priority, 0)')
    source = replace(source, '''            running = FALSE;
            for (int j = 0; j < i; j++)''', '''            running = FALSE;
            if (st_capture_shared) st_capture_stop_readers();
            for (int j = 0; j < i; j++)''')
    source = replace(source, '''            WinDivertClose(windivert_handle);
            windivert_handle = INVALID_HANDLE_VALUE;''', '''            WinDivertClose(windivert_handle);
            windivert_handle = INVALID_HANDLE_VALUE;
            if (st_capture_shared) st_capture_clear_stop();''')
    source = replace(source, '''        WinDivertShutdown(windivert_handle, WINDIVERT_SHUTDOWN_BOTH);
        WinDivertClose(windivert_handle);''', '''        if (st_capture_shared)
            st_capture_stop_readers();
        else
            WinDivertShutdown(windivert_handle, WINDIVERT_SHUTDOWN_BOTH);
        WinDivertClose(windivert_handle);
        if (st_capture_shared) st_capture_clear_stop();''')
    path.write_text(source, encoding='utf-8')


def cli(path):
    shutil.copyfile(Path(__file__).with_name('native') / 'windows_capture_cli.h', path.parent / 'st_capture_cli.h')
    source = path.read_text(encoding='utf-8-sig')
    source = replace(source, 'int main(int argc, char* argv[])',
                     '#include "st_capture_cli.h"\n\nint main(int argc, char* argv[])')
    source = replace(source, '    bool do_upd       = false;',
                     '    bool do_upd       = false;\n    bool transferred_capture = false;')
    source = replace(source, '        else if (strcmp(argv[i], "--profile") == 0)', '''        else if (strcmp(argv[i], "--capture-stdin") == 0)
        {
            if (transferred_capture) return 1;
            transferred_capture = true;
        }
        else if (strcmp(argv[i], "--profile") == 0)''')
    source = replace(source, '    if (!g_Start())', '    if (!st_cli_start(transferred_capture))')
    path.write_text(source, encoding='utf-8')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('path', type=Path)
    parser.add_argument('--cli', action='store_true')
    args = parser.parse_args()
    cli(args.path) if args.cli else core(args.path)
