#include <stdint.h>

extern int32_t iris_drive_cli_main(int32_t argc, const char *const *argv);

int main(int argc, const char *const *argv) {
    return (int)iris_drive_cli_main((int32_t)argc, argv);
}
