/* Only constant strings enter the RTF control stream. Document bytes are
   escaped individually. On overflow the plain EDIT output remains usable. */
static char rtf[131072];
static Word length;
static int overflow;

static void raw(const char *p) {
    while (*p) {
        if (length >= sizeof rtf - 1) { overflow = 1; return; }
        rtf[length++] = *p++;
    }
}

static void begin_document(void) {
    raw("{\\rtf1\\ansi\\deff0"
        "{\\fonttbl{\\f0\\fswiss Arial;}{\\f1\\fmodern Courier New;}}"
        "{\\colortbl;\\red24\\green37\\blue52;\\red0\\green74\\blue121;"
        "\\red0\\green99\\blue90;\\red28\\green72\\blue165;}");
}

static void paragraph(int title, int block) {
    raw("\\pard\\plain\\li180\\ri180\\f0\\fs22\\cf1 ");
    if (title) {
        raw("\\b\\cf2\\sb100\\sa60 ");
        raw(title == 1 ? "\\fs36 " : title == 2 ? "\\fs29 " : "\\fs25 ");
    } else if (block) raw("\\li320\\f1\\fs20\\cf3 ");
}

static void literal(char c) {
    if (c == '\n') { raw("\\par\n"); return; }
    if (c == '{' || c == '}' || c == '\\') raw("\\");
    char text[2] = {c, 0};
    raw(text);
}
