#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#define WIN32_LEAN_AND_MEAN
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

typedef int (__cdecl *iris_drive_cli_main_os_fn)(void);

#define IDRIVE_PATH_CAP 32768

int main(void) {
    wchar_t *path = (wchar_t *)calloc(IDRIVE_PATH_CAP, sizeof(wchar_t));
    if (path == NULL) {
        fprintf(stderr, "error: out of memory locating iris_drive_app_core.dll\n");
        return 127;
    }

    DWORD len = GetModuleFileNameW(NULL, path, IDRIVE_PATH_CAP);
    if (len == 0 || len >= IDRIVE_PATH_CAP) {
        fprintf(stderr, "error: locating idrive.exe (win32 error %lu)\n", GetLastError());
        free(path);
        return 127;
    }

    wchar_t *slash = NULL;
    for (DWORD i = 0; i < len; i++) {
        if (path[i] == L'\\' || path[i] == L'/') {
            slash = path + i;
        }
    }
    if (slash == NULL) {
        fprintf(stderr, "error: unexpected idrive.exe path\n");
        free(path);
        return 127;
    }

    static const wchar_t dll_name[] = L"iris_drive_app_core.dll";
    size_t dir_len = (size_t)(slash - path) + 1;
    size_t dll_len = sizeof(dll_name) / sizeof(dll_name[0]);
    if (dir_len + dll_len > IDRIVE_PATH_CAP) {
        fprintf(stderr, "error: iris_drive_app_core.dll path is too long\n");
        free(path);
        return 127;
    }
    memcpy(path + dir_len, dll_name, sizeof(dll_name));

    HMODULE core = LoadLibraryExW(
        path,
        NULL,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (core == NULL) {
        fprintf(
            stderr,
            "error: loading iris_drive_app_core.dll failed (win32 error %lu)\n",
            GetLastError());
        free(path);
        return 127;
    }
    free(path);

    FARPROC symbol = GetProcAddress(core, "iris_drive_cli_main_os");
    if (symbol == NULL) {
        fprintf(
            stderr,
            "error: iris_drive_app_core.dll is missing iris_drive_cli_main_os (win32 error %lu)\n",
            GetLastError());
        return 127;
    }

    iris_drive_cli_main_os_fn entry = NULL;
    memcpy(&entry, &symbol, sizeof(entry));
    return entry();
}
