#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifndef PATH_MAX
#define PATH_MAX 4096
#endif

static int argv0_is_idrive(const char *arg0) {
    if (arg0 == NULL || arg0[0] == '\0') {
        return 0;
    }
    const char *slash = strrchr(arg0, '/');
    const char *base = slash != NULL ? slash + 1 : arg0;
    return strcmp(base, "idrive") == 0;
}

int main(int argc, char **argv) {
    char exe_path[PATH_MAX];
    ssize_t len = readlink("/proc/self/exe", exe_path, sizeof(exe_path) - 1);
    if (len < 0) {
        fprintf(stderr, "error: locating idrive launcher: %s\n", strerror(errno));
        return 127;
    }
    exe_path[len] = '\0';

    char *slash = strrchr(exe_path, '/');
    if (slash == NULL) {
        fprintf(stderr, "error: unexpected launcher path: %s\n", exe_path);
        return 127;
    }

    static const char target_name[] = "iris-drive";
    size_t dir_len = (size_t)(slash - exe_path) + 1;
    if (dir_len + sizeof(target_name) > sizeof(exe_path)) {
        fprintf(stderr, "error: launcher path is too long\n");
        return 127;
    }
    memcpy(exe_path + dir_len, target_name, sizeof(target_name));

    char **exec_argv = NULL;
    if (argc > 0 && argv != NULL && argv0_is_idrive(argv[0])) {
        exec_argv = argv;
    } else {
        size_t count = argc > 0 ? (size_t)argc : 1;
        exec_argv = calloc(count + 1, sizeof(char *));
        if (exec_argv == NULL) {
            fprintf(stderr, "error: out of memory launching idrive\n");
            return 127;
        }
        exec_argv[0] = "idrive";
        for (size_t i = 1; i < count; i++) {
            exec_argv[i] = argv[i];
        }
        exec_argv[count] = NULL;
    }

    execv(exe_path, exec_argv);
    fprintf(stderr, "error: executing %s: %s\n", exe_path, strerror(errno));
    return 127;
}
