/* Shared, bounded Markdown subset for small 386 DOS and Win32 systems. */
typedef unsigned int Word;
static char input[16385], output[30000];
static Word used, col;
static int full;

#if defined(GUI) || defined(TEST_RTF)
#include "rich.h"
#define STYLE(x) do { x; } while (0)
#define WRAP 0
#else
#define STYLE(x) ((void)0)
#define WRAP 1
#endif

static void put(char c) {
    if (used >= sizeof output - 2) { full = 1; return; }
    STYLE(literal(c));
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

/* Skip only table rows whose cells contain nothing but image tags. */
static int image_row(char *p) {
    if (*p != '|') return 0;
    int seen = 0;
    while (*p) {
        if (*p == ' ' || *p == '|' || *p == '\t') { p++; continue; }
        if (!starts(p, "<img ")) return 0;
        while (*p && *p != '>') p++;
        if (!*p) return 0;
        p++;
        seen = 1;
    }
    return seen;
}

static void render(void) {
    STYLE(begin_document());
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
            if (q != line && *q == ' ') { title = q - line; line = q + 1; }
            if (image_row(line) || starts(line, "| :---") || starts(line, "|---")) continue;
        }
        STYLE(paragraph(title, block));
        int strong = 0;
        while (*line) {
            if (!block && *line == '`') {
                code = !code;
                STYLE(raw(code ? "\\f1\\cf3 " : title ? "\\f0\\cf2 " : "\\f0\\cf1 "));
                line++;
                continue;
            }
            if (!code && starts(line, "**")) {
                strong = !strong;
                STYLE(raw(strong || title ? "\\b " : "\\b0 "));
                line += 2;
                continue;
            }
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
                        STYLE(raw("{\\ul\\cf4 "));
                        while (*line) {
                            if (WRAP && col >= 76) put('\n');
                            unsigned char c = *line++;
                            put(c < 32 || c >= 127 ? '?' : c);
                        }
                        STYLE(raw("}"));
                        line = url + 1;
                        continue;
                    }
                }
            }
            if (WRAP && *line == ' ' && !code) {
                Word n = 1;
                while (line[n] && line[n] != ' ') n++;
                if (col && col + n > 76) { put('\n'); line++; continue; }
            }
            if (WRAP && col >= 76) put('\n');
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
        if (WRAP && title) {
            while (width--) put('=');
            put('\n');
        }
    }
    STYLE(raw("}"));
    output[used] = 0;
}

#ifdef TEST_RTF
#include <stdio.h>
int main(void) {
    if (fread(input, 1, sizeof input, stdin) >= sizeof input) return 1;
    render();
    if (full || overflow) return 1;
    return fwrite(rtf, 1, length, stdout) != length;
}
#elif defined(DOS)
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
/* 32-bit WNDCLASSA layout. The frame owns the caption, the child owns text. */
static int edit;
static int __attribute__((stdcall)) frame_proc(int hwnd, Word msg, Word wp, Word lp) {
    if (msg == 5 && edit) { /* WM_SIZE */
        MoveWindow(edit, 0, 0, lp & 65535, lp >> 16, 1);
        return 0;
    }
    if (msg == 7 && edit) { /* WM_SETFOCUS */
        SetFocus(edit);
        return 0;
    }
    if (msg == 2) { /* WM_DESTROY */
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

/* RichEdit 1.0 uses a 32-bit EDITSTREAM and a stdcall callback. */
static Word __attribute__((stdcall)) stream(Word cookie, char *buf, int size, int *read) {
    Word *pos = (Word *)cookie;
    int n = 0;
    while (n < size && *pos < length) buf[n++] = rtf[(*pos)++];
    *read = n;
    return 0;
}

static int styled(int parent, Word *rect, int instance) {
    char path[260];
    static const char suffix[] = "\\RICHED32.DLL";
    Word n = GetSystemDirectoryA(path, sizeof path);
    if (!n || n > sizeof path - sizeof suffix || overflow || !length) return 0;
    for (Word i = 0; i < sizeof suffix; i++) path[n+i] = suffix[i];
    if (!LoadLibraryA(path)) return 0;
    int child = CreateWindowExA(0, "RICHEDIT", "", 0x50200044, 0, 0,
                                rect[2], rect[3], parent, 1, instance, 0);
    if (!child) return 0;
    Word pos = 0;
    Word es[3] = {(Word)&pos, 0, (Word)stream};
    SendMessageA(child, 0x435, 0, sizeof rtf); /* EM_EXLIMITTEXT */
    int count = SendMessageA(child, 0x449, 2, es); /* EM_STREAMIN, SF_RTF */
    if (es[1] || !count || pos != length) {
        DestroyWindow(child);
        return 0;
    }
    SendMessageA(child, 0xcf, 1, 0); /* EM_SETREADONLY */
    SendMessageA(child, 0xb1, 0, 0); /* EM_SETSEL */
    SendMessageA(child, 0xb7, 0, 0); /* EM_SCROLLCARET */
    return child;
}

static void show(char *s, int n) {
    int instance = GetModuleHandleA(0);
    Word wc[10] = {0, (Word)frame_proc, 0, 0, instance, 0,
                   LoadCursorA(0, 32512), 6, 0, (Word)"MDViewFrame"};
    if (!RegisterClassA(wc)) goto failed;
    int w = CreateWindowExA(0, "MDViewFrame", "PIL Markdown Viewer", 0x00cf0000,
                            24, 24, 560, 400, 0, 0, instance, 0);
    Word rect[4];
    if (!w || !GetClientRect(w, rect)) goto failed;
    /* WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_READONLY | ES_MULTILINE */
    if (s == output) edit = styled(w, rect, instance);
    if (!edit) edit = CreateWindowExA(0, "EDIT", s, 0x50200804, 0, 0, rect[2], rect[3],
                           w, 1, instance, 0);
    if (!edit) goto failed;
    ShowWindow(w, 1);
    SetFocus(edit);
    Word msg[8];
    while (GetMessageA(msg, 0, 0, 0) > 0) {
        TranslateMessage(msg);
        DispatchMessageA(msg);
    }
    return;
failed:
    MessageBoxA(0, "Cannot open text window", "MDView", 16);
    ExitProcess(1);
}
#else
static void show(char *s, int n) {
    Word written;
    WriteFile(GetStdHandle(-11), s, n, &written, 0);
}
#endif
#endif

#ifndef TEST_RTF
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
#endif
