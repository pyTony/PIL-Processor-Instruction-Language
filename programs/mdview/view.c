/* Shared, bounded Markdown subset for small 386 DOS and Win32 systems. */
typedef unsigned int Word;
static char input[16385], output[30000];
static Word used, col;
static int full;

static void put(char c) {
    if (used >= sizeof output - 2) { full = 1; return; }
    if (c == '\n') {
        output[used++] = '\r';
        col = 0;
    } else col++;
    output[used++] = c;
}

static int starts(char *s, const char *prefix) {
    while (*prefix) if (*s++ != *prefix++) return 0;
    return 1;
}

static void render(void) {
    char *p = input;
    int block = 0;
    while (*p) {
        char *line = p;
        while (*p && *p != '\n' && *p != '\r') p++;
        if (*p == '\r') *p++ = 0;
        if (*p == '\n') *p++ = 0;
        if (starts(line, "```")) { block = !block; continue; }
        int title = 0, code = block;
        if (!block) {
            char *q = line;
            while (*q == '#') q++;
            if (q != line && *q == ' ') { title = 1; line = q + 1; }
            if (starts(line, "| :---") || starts(line, "|---")) continue;
        }
        while (*line) {
            if (!block && *line == '`') { code = !code; line++; continue; }
            if (!code && starts(line, "**")) { line += 2; continue; }
            if (!code && starts(line, "<img ")) {
                while (*line && *line != '>') line++;
                if (*line) line++;
                continue;
            }
            if (!code && *line == '[') {
                char *end = line + 1;
                while (*end && *end != ']') end++;
                if (starts(end, "](")) {
                    char *url = end + 2;
                    while (*url && *url != ')') url++;
                    if (*url) { line++; *end = 0;
                        while (*line) {
                            if (col >= 76) put('\n');
                            unsigned char c = *line++;
                            put(c < 32 || c >= 127 ? '?' : c);
                        }
                        line = url + 1;
                        continue;
                    }
                }
            }
            if (*line == ' ' && !code) {
                Word n = 1;
                while (line[n] && line[n] != ' ') n++;
                if (col && col + n > 76) { put('\n'); line++; continue; }
            }
            if (col >= 76) put('\n');
            unsigned char c = *line++;
            if (c == '\t') c = ' ';
            if (c >= 128) {
                c = (c == 0xe2 && starts(line, "\x80\x93")) ? '-' : '?';
                while ((*line & 0xc0) == 0x80) line++;
            }
            put(c < 32 || c >= 127 ? '?' : c);
        }
        Word width = col;
        put('\n');
        if (title) {
            while (width--) put('=');
            put('\n');
        }
    }
    output[used] = 0;
}

#ifdef DOS
static int dos(int ax, int bx, int cx, const void *dx) {
    __asm__ volatile ("int $0x21; jnc 1f; mov $-1,%%eax; 1:"
        : "+a"(ax) : "b"(bx), "c"(cx), "d"(dx) : "cc","memory");
    return ax;
}
static void show(char *s, int n) { dos(0x4000, 1, n, s); }
static int load(void) {
    char *path = (char *)0x81;
    while (*path == ' ') path++;
    char *q = path;
    while (*q && *q != 13) q++;
    *q = 0;
    int fd = dos(0x3d00, 0, 0, *path ? path : "README.MD");
    if (fd < 0) return -1;
    int n = dos(0x3f00, fd, sizeof input, input);
    dos(0x3e00, fd, 0, 0);
    return n;
}
#else
#include "api.h"
static int load(void) {
    char *p = GetCommandLineA();
    int quote = 0;
    while (*p && (quote || *p != ' ')) if (*p++ == '"') quote ^= 1;
    while (*p == ' ') p++;
    if (*p == '"') {
        char *end = ++p;
        while (*end && *end != '"') end++;
        *end = 0;
    }
    int fd = CreateFileA(*p ? p : "README.MD", 0x80000000, 1, 0, 3, 0, 0);
    Word n = 0;
    if (fd == -1) return -1;
    int ok = ReadFile(fd, input, sizeof input, &n, 0);
    CloseHandle(fd);
    return ok ? (int)n : -1;
}
#ifdef GUI
/* A top-level read-only multiline EDIT supplies scrolling and selection. */
static void show(char *s, int n) {
    int w = CreateWindowExA(0, "EDIT", s, 0x10cf0000 | 0x200000 | 0x804,
                            24, 24, 560, 400, 0, 0, GetModuleHandleA(0), 0);
    if (!w) { MessageBoxA(0, "Cannot open text window", "MDView", 16); ExitProcess(1); }
    Word msg[8];
    while (IsWindow(w) && GetMessageA(msg, 0, 0, 0) > 0) {
        TranslateMessage(msg);
        DispatchMessageA(msg);
    }
}
#else
static void show(char *s, int n) {
    Word written;
    WriteFile(GetStdHandle(-11), s, n, &written, 0);
}
#endif
#endif

int run(void) {
    static char error[] = "MDView: supply a readable Markdown file up to 16 KiB.\r\n";
    int n = load();
    if (n >= 0 && n < (int)sizeof input) {
        input[n] = 0;
        render();
        if (!full) { show(output, used); return 0; }
    }
    show(error, sizeof error - 1);
    return 1;
}
