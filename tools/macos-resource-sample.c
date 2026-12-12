// xcrun clang -O2 tools/macos-resource-sample.c -o /tmp/nami-resource-sample
// One sample of externally attributed PIDs. Never infer ownership from process names.
#include <errno.h>
#include <inttypes.h>
#include <libproc.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <time.h>

int main(int argc, char **argv) {
    enum { MAX_PIDS = 32 };
    int pids[MAX_PIDS];
    struct rusage_info_v4 usage[MAX_PIDS];
    int count = 0;
    uint64_t total = 0;
    if (argc < 2 || argc > MAX_PIDS + 1) {
        fprintf(stderr, "usage: %s host_pid [attributed_helper_pid ...] (up to %d)\n", argv[0], MAX_PIDS);
        return 2;
    }
    for (int i = 1; i < argc; ++i) {
        char *end;
        errno = 0;
        long pid = strtol(argv[i], &end, 10);
        if (errno || *end || pid <= 0 || pid > INT_MAX) {
            fputs("invalid pid\n", stderr);
            return 2;
        }
        int j = 0;
        while (j < count && pids[j] != pid) ++j;
        if (j == count) pids[count++] = (int)pid;
    }
    uint64_t start = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
    for (int i = 0; i < count; ++i) {
        if (proc_pid_rusage(pids[i], RUSAGE_INFO_V4, (rusage_info_t *)&usage[i]) != 0) {
            perror("incomplete process sample");
            return 1;
        }
        total += usage[i].ri_phys_footprint;
    }
    uint64_t end = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
    printf("{\"monotonic_ns\":%" PRIu64 ",\"sample_span_ns\":%" PRIu64
           ",\"attributed_footprint_bytes\":%" PRIu64 ",\"processes\":[", start, end - start, total);
    for (int i = 0; i < count; ++i) {
        printf("%s{\"pid\":%d,\"start_abstime\":%" PRIu64 ",\"footprint_bytes\":%" PRIu64
               ",\"user_cpu_abstime\":%" PRIu64 ",\"system_cpu_abstime\":%" PRIu64
               ",\"package_idle_wakeups\":%" PRIu64 "}",
               i ? "," : "", pids[i], usage[i].ri_proc_start_abstime, usage[i].ri_phys_footprint,
               usage[i].ri_user_time, usage[i].ri_system_time, usage[i].ri_pkg_idle_wkups);
    }
    puts("]}");
    return 0;
}
