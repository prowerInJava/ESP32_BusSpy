from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class ClockSyncTests(unittest.TestCase):
    def test_production_clock_mapping(self):
        compiler = next((path for name in ("cc", "gcc", "clang")
                         if (path := shutil.which(name))), None)
        if compiler is None:
            self.skipTest("A native C compiler is required")
        source = Path(__file__).resolve().parents[1] / "firmware" / "main"
        with tempfile.TemporaryDirectory(prefix="busspy-clock-") as directory:
            root = Path(directory)
            for name in ("clock_sync.c", "clock_sync.h"):
                shutil.copyfile(source / name, root / name)
            (root / "freertos").mkdir()
            (root / "freertos" / "FreeRTOS.h").write_text(
                "typedef int portMUX_TYPE;\n"
                "#define portMUX_INITIALIZER_UNLOCKED 0\n"
                "#define taskENTER_CRITICAL(lock) ((void)(lock))\n"
                "#define taskEXIT_CRITICAL(lock) ((void)(lock))\n",
                encoding="utf-8")
            (root / "esp_timer.h").write_text(
                "#include <stdint.h>\nint64_t esp_timer_get_time(void);\n",
                encoding="utf-8")
            (root / "mcp2518fd.h").write_text(
                "#include <stdbool.h>\n#include <stdint.h>\n"
                "#define MCP2518FD_COUNT 2\n#define ESP_OK 0\n"
                "typedef int esp_err_t;\n"
                "typedef struct { unsigned index; } mcp2518fd_t;\n"
                "mcp2518fd_t *mcp2518fd_get(unsigned index);\n"
                "bool mcp2518fd_is_ready(mcp2518fd_t *dev);\n"
                "esp_err_t mcp2518fd_read_timestamp(mcp2518fd_t *dev, "
                "uint64_t *timestamp_us, uint32_t *generation);\n",
                encoding="utf-8")
            (root / "test.c").write_text(HARNESS, encoding="utf-8")
            executable = root / "clock-test.exe"
            subprocess.run([compiler, "-std=c11", "-Wall", "-Wextra", "-Werror",
                            "-I", str(root), str(root / "clock_sync.c"),
                            str(root / "test.c"), "-o", str(executable)],
                           check=True, timeout=60)
            subprocess.run([str(executable)], check=True, timeout=10)


HARNESS = r'''
#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include "clock_sync.h"
#include "mcp2518fd.h"

static int64_t now = 1000000;
static int64_t origin[2] = {0, 700000};
static bool ready[2] = {true, true};
static uint32_t generations[2] = {1, 1};
static int delay_us;
static bool reset_during_read;
static double rate[2] = {1.0, 1.0};
static mcp2518fd_t devices[2] = {{0}, {1}};

int64_t esp_timer_get_time(void)
{
    int64_t value = now;
    now += 2;
    return value;
}

mcp2518fd_t *mcp2518fd_get(unsigned index)
{
    return &devices[index];
}

bool mcp2518fd_is_ready(mcp2518fd_t *dev)
{
    return ready[dev->index];
}

static uint64_t local_time(unsigned index)
{
    return (uint64_t)((now - origin[index]) * rate[index]) + 1000;
}

esp_err_t mcp2518fd_read_timestamp(mcp2518fd_t *dev,
                                  uint64_t *timestamp_us, uint32_t *generation)
{
    if (reset_during_read && dev->index == 1) {
        clock_sync_invalidate(1);
        generations[1]++;
        reset_during_read = false;
    }
    now += delay_us;
    *timestamp_us = local_time(dev->index);
    *generation = generations[dev->index];
    return ESP_OK;
}

static void check_alignment(int64_t tolerance)
{
    uint64_t expected = local_time(0);
    uint64_t actual = clock_sync_local_to_master(1, local_time(1), generations[1]);
    assert(actual != 0);
    assert(llabs((int64_t)actual - (int64_t)expected) <= tolerance);
}

int main(void)
{
    clock_sync_reset();
    assert(!clock_sync_channel_valid(0));
    assert(!clock_sync_channel_valid(1));
    assert(clock_sync_local_to_master(1, 1234, generations[1]) == 0);
    assert(clock_sync_sample());
    assert(clock_sync_channel_valid(0));
    assert(clock_sync_channel_valid(1));
    assert(!clock_sync_channel_valid(2));
    check_alignment(10);
    int64_t esp = now;
    int64_t master = clock_sync_esp_to_mcp(esp);
    assert(llabs(clock_sync_mcp_to_esp((uint64_t)master) - esp) <= 2);

    rate[1] = 1.0001;
    for (int i = 0; i < 200; i++) {
        now += 500000;
        assert(clock_sync_sample());
    }
    now += 400000;
    check_alignment(20);

    uint64_t old_follower = local_time(1);
    uint32_t old_generation = generations[1];
    clock_sync_invalidate(1);
    assert(clock_sync_channel_valid(0));
    assert(!clock_sync_channel_valid(1));
    origin[1] = now;
    generations[1]++;
    assert(clock_sync_sample());
    assert(clock_sync_local_to_master(1, old_follower, old_generation) == 0);
    check_alignment(10);

    reset_during_read = true;
    assert(clock_sync_sample());
    assert(!clock_sync_channel_valid(1));
    assert(clock_sync_sample());
    check_alignment(10);

    now += 3000001;
    reset_during_read = true;
    assert(clock_sync_sample());
    assert(clock_sync_channel_valid(0));
    assert(!clock_sync_channel_valid(1));
    assert(clock_sync_sample());
    check_alignment(10);

    uint64_t old_master = local_time(0);
    old_generation = generations[0];
    origin[0] = now;
    generations[0]++;
    assert(clock_sync_sample());
    assert(clock_sync_local_to_master(0, old_master, old_generation) == 0);
    check_alignment(10);
    clock_sync_invalidate(0);
    assert(!clock_sync_channel_valid(0));
    assert(!clock_sync_channel_valid(1));
    assert(clock_sync_sample());

    ready[1] = false;
    now += 3000001;
    assert(clock_sync_sample());
    assert(clock_sync_channel_valid(0));
    assert(!clock_sync_channel_valid(1));
    assert(clock_sync_local_to_master(1, local_time(1), generations[1]) == 0);
    ready[1] = true;
    assert(clock_sync_sample());

    ready[0] = false;
    now += 3000001;
    assert(!clock_sync_sample());
    assert(!clock_sync_channel_valid(0));
    assert(!clock_sync_channel_valid(1));
    assert(clock_sync_esp_to_mcp(now) == 0);
    ready[0] = true;

    delay_us = 3000;
    assert(!clock_sync_sample());
    assert(!clock_sync_channel_valid(0));
    delay_us = 0;
    assert(clock_sync_sample());
    check_alignment(10);
    return 0;
}
'''


if __name__ == "__main__":
    unittest.main()
