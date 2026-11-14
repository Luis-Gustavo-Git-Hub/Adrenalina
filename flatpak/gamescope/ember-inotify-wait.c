#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <limits.h>
#include <poll.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

static long long monotonic_ms(void)
{
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0)
        return -1;
    return (long long)now.tv_sec * 1000 + now.tv_nsec / 1000000;
}

static int watch_path(int fd, const char *path)
{
    if (access(path, F_OK) != 0)
        return 0;
    return inotify_add_watch(fd, path, IN_CREATE | IN_MOVED_TO | IN_ATTRIB) >= 0;
}

static int find_target(const char *root, char *var_path, size_t var_size)
{
    if (snprintf(var_path, var_size, "%s/var", root) >= (int)var_size)
        return 0;
    DIR *var = opendir(var_path);
    if (!var)
        return 0;

    struct dirent *entry;
    int found = 0;
    while ((entry = readdir(var)) != NULL) {
        if (strncmp(entry->d_name, "tmp-", 4) != 0)
            continue;
        char candidate[PATH_MAX];
        if (snprintf(candidate, sizeof(candidate), "%s/%s/usr/bin", var_path,
                     entry->d_name) >= (int)sizeof(candidate))
            continue;
        struct stat info;
        if (stat(candidate, &info) == 0 && S_ISDIR(info.st_mode)) {
            found = 1;
            break;
        }
    }
    closedir(var);
    return found;
}

static void refresh_watches(int fd, const char *root, const char *var_path)
{
    (void)watch_path(fd, var_path);
    DIR *var = opendir(var_path);
    if (!var)
        return;
    struct dirent *entry;
    while ((entry = readdir(var)) != NULL) {
        if (strncmp(entry->d_name, "tmp-", 4) != 0)
            continue;
        char temp[PATH_MAX];
        char usr[PATH_MAX];
        if (snprintf(temp, sizeof(temp), "%s/var/%s", root, entry->d_name) >= (int)sizeof(temp) ||
            snprintf(usr, sizeof(usr), "%s/usr", temp) >= (int)sizeof(usr))
            continue;
        (void)watch_path(fd, temp);
        (void)watch_path(fd, usr);
    }
    closedir(var);
}

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "usage: ember-inotify-wait PRESSURE_VESSEL_ROOT TIMEOUT_SECONDS\n");
        return 2;
    }
    char *end = NULL;
    long timeout = strtol(argv[2], &end, 10);
    if (!end || *end || timeout < 1 || timeout > 600) {
        fprintf(stderr, "invalid timeout (expected 1..600 seconds)\n");
        return 2;
    }
    const char *root = argv[1];
    char var_path[PATH_MAX];
    if (!find_target(root, var_path, sizeof(var_path))) {
        char initial_var[PATH_MAX];
        if (snprintf(initial_var, sizeof(initial_var), "%s/var", root) >= (int)sizeof(initial_var))
            return 2;
        if (access(initial_var, F_OK) != 0) {
            fprintf(stderr, "Pressure Vessel var directory is missing\n");
            return 1;
        }
        memcpy(var_path, initial_var, strlen(initial_var) + 1);
    }
    if (find_target(root, var_path, sizeof(var_path)))
        return 0;

    int fd = inotify_init1(IN_CLOEXEC | IN_NONBLOCK);
    if (fd < 0) {
        perror("inotify_init1");
        return 2;
    }
    refresh_watches(fd, root, var_path);
    const long long start_ms = monotonic_ms();
    if (start_ms < 0) {
        perror("clock_gettime");
        close(fd);
        return 2;
    }
    const long long timeout_ms = (long long)timeout * 1000;
    char events[8192];
    for (;;) {
        long long elapsed_ms = monotonic_ms() - start_ms;
        if (elapsed_ms >= timeout_ms)
            break;
        struct pollfd poll_fd = {.fd = fd, .events = POLLIN};
        int remaining = (int)(timeout_ms - elapsed_ms);
        int result = poll(&poll_fd, 1, remaining);
        if (result == 0)
            break;
        if (result < 0) {
            if (errno == EINTR)
                continue;
            perror("poll");
            close(fd);
            return 2;
        }
        while (read(fd, events, sizeof(events)) > 0) {
        }
        if (find_target(root, var_path, sizeof(var_path))) {
            close(fd);
            return 0;
        }
        refresh_watches(fd, root, var_path);
    }
    close(fd);
    fprintf(stderr, "timed out waiting for Pressure Vessel usr/bin\n");
    return 1;
}
