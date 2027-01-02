/*
 * Standalone C wait4() latency and peak RSS harness for ALEPH benchmarks.
 *
 * Avoids Python's fork() RSS floor (~11.5 MiB) by spawning the target binary
 * directly from a minimal C process and reading ru_maxrss via wait4(2).
 *
 * Usage:
 *   rss_timer [--quiet] [--json] [--] <program> [args...]
 *
 * Measurement output is always written to stderr so the child's stdout is
 * never corrupted. --quiet redirects the child's stdout and stderr to
 * /dev/null (after keeping the harness's own stderr intact for the report).
 * The harness exits with the child's exit code (or 128 + signal if killed).
 */
#define _DEFAULT_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static double timespec_diff_ms(struct timespec a, struct timespec b) {
    double sec = (double)(b.tv_sec - a.tv_sec);
    double nsec = (double)(b.tv_nsec - a.tv_nsec);
    return sec * 1000.0 + nsec / 1e6;
}

static double timeval_to_ms(struct timeval tv) {
    return (double)tv.tv_sec * 1000.0 + (double)tv.tv_usec / 1000.0;
}

static long ru_maxrss_to_kib(long raw) {
#ifdef __APPLE__
    return raw / 1024;
#else
    return raw;
#endif
}

int main(int argc, char **argv) {
    int quiet = 0;
    int json = 0;
    int idx = 1;

    while (idx < argc) {
        if (strcmp(argv[idx], "--") == 0) {
            idx++;
            break;
        } else if (strcmp(argv[idx], "--quiet") == 0 || strcmp(argv[idx], "-q") == 0) {
            quiet = 1;
            idx++;
        } else if (strcmp(argv[idx], "--json") == 0 || strcmp(argv[idx], "-j") == 0) {
            json = 1;
            idx++;
        } else {
            break;
        }
    }

    if (idx >= argc) {
        fprintf(stderr, "usage: %s [--quiet] [--json] [--] <program> [args...]\n",
                argc > 0 ? argv[0] : "rss_timer");
        return 2;
    }

    char **child_argv = &argv[idx];

    struct timespec t0, t1;
    if (clock_gettime(CLOCK_MONOTONIC, &t0) != 0) {
        perror("rss_timer: clock_gettime");
        return 126;
    }

    pid_t pid = fork();
    if (pid < 0) {
        perror("rss_timer: fork");
        return 126;
    }

    if (pid == 0) {
        if (quiet) {
            int devnull = open("/dev/null", O_WRONLY);
            if (devnull >= 0) {
                dup2(devnull, STDOUT_FILENO);
                dup2(devnull, STDERR_FILENO);
                if (devnull > STDERR_FILENO) {
                    close(devnull);
                }
            }
        }
        execvp(child_argv[0], child_argv);
        fprintf(stderr, "rss_timer: execvp(%s): %s\n", child_argv[0], strerror(errno));
        _exit(127);
    }

    int status = 0;
    struct rusage ru;
    memset(&ru, 0, sizeof(ru));
    pid_t w;
    do {
        w = wait4(pid, &status, 0, &ru);
    } while (w < 0 && errno == EINTR);

    if (clock_gettime(CLOCK_MONOTONIC, &t1) != 0) {
        perror("rss_timer: clock_gettime");
        return 126;
    }

    if (w < 0) {
        perror("rss_timer: wait4");
        return 126;
    }

    struct rusage self_ru;
    memset(&self_ru, 0, sizeof(self_ru));
    (void)getrusage(RUSAGE_SELF, &self_ru);

    int exit_code = 0;
    int sig = 0;
    if (WIFEXITED(status)) {
        exit_code = WEXITSTATUS(status);
    } else if (WIFSIGNALED(status)) {
        sig = WTERMSIG(status);
        exit_code = 128 + sig;
    }

    double wall_ms = timespec_diff_ms(t0, t1);
    double user_ms = timeval_to_ms(ru.ru_utime);
    double sys_ms = timeval_to_ms(ru.ru_stime);
    long peak_rss_kib = ru_maxrss_to_kib(ru.ru_maxrss);
    long self_rss_kib = ru_maxrss_to_kib(self_ru.ru_maxrss);

    if (json) {
        fprintf(stderr,
                "{\"exit_code\":%d,\"signal\":%d,\"wall_ms\":%.3f,\"user_ms\":%.3f,"
                "\"sys_ms\":%.3f,\"peak_rss_kib\":%ld,\"harness_rss_kib\":%ld}\n",
                exit_code, sig, wall_ms, user_ms, sys_ms, peak_rss_kib, self_rss_kib);
    } else {
        fprintf(stderr,
                "exit=%d signal=%d wall_ms=%.3f user_ms=%.3f sys_ms=%.3f "
                "peak_rss_kib=%ld harness_rss_kib=%ld\n",
                exit_code, sig, wall_ms, user_ms, sys_ms, peak_rss_kib, self_rss_kib);
    }

    return exit_code;
}
