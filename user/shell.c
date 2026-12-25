#include "ulib.h"
#include "bpf.h"
#include "shgrep.h"
#include "shsed.h"
#include "shmath.h"
#include "shsplit.h"
#include "shbrace.h"
#include "shquote.h"
#include "shtest.h"
#include "lsfmt.h"
#include "shsort.h"
#include "shtxt.h"
#include "patchcore.h"

static long sh_run_linux_fg(const char *line, const char *prog);

static void perr(const char *s);

static void itoa_simple(int v, char *out) {
    char tmp[12];
    int i = 0, neg = (v < 0);
    unsigned uv = neg ? (unsigned)(-(long)v) : (unsigned)v;
    if (uv == 0) tmp[i++] = '0';
    while (uv) { tmp[i++] = (char)('0' + uv % 10); uv /= 10; }
    int j = 0;
    if (neg) out[j++] = '-';
    while (i > 0) out[j++] = tmp[--i];
    out[j] = '\0';
}

static void ltoa_simple(long v, char *out) {
    char tmp[24];
    int i = 0, neg = (v < 0);
    unsigned long uv = neg ? (unsigned long)(-v) : (unsigned long)v;
    if (uv == 0) tmp[i++] = '0';
    while (uv) { tmp[i++] = (char)('0' + uv % 10); uv /= 10; }
    int j = 0;
    if (neg) out[j++] = '-';
    while (i > 0) out[j++] = tmp[--i];
    out[j] = '\0';
}

static void utoa_base(unsigned long v, int base, int upper, char *out) {
    const char *digs = upper ? "0123456789ABCDEF" : "0123456789abcdef";
    char tmp[24]; int i = 0;
    if (v == 0) tmp[i++] = '0';
    while (v) { tmp[i++] = digs[v % (unsigned)base]; v /= (unsigned)base; }
    int j = 0;
    while (i > 0) out[j++] = tmp[--i];
    out[j] = '\0';
}

static int g_status;
static int g_returning;
static int g_loopbrk;
static int g_loopdepth;
static int g_xtrace;
static int g_errexit;
static int g_errexit_tripped;
static int g_cond_depth;
static char *g_read_src; static long g_read_pos, g_read_len; static int g_reading;
static int sh_read_next(char *out, int cap) {
    if (!g_reading || g_read_pos >= g_read_len) return 0;
    int o = 0;
    while (g_read_pos < g_read_len && g_read_src[g_read_pos] != '\n') {
        if (o < cap - 1) out[o++] = g_read_src[g_read_pos];
        g_read_pos++;
    }
    if (g_read_pos < g_read_len && g_read_src[g_read_pos] == '\n') g_read_pos++;
    out[o] = 0;
    return 1;
}
static int source_depth;
static char prevcwd[128];
static void scpy(char *d, const char *s) { int i = 0; while (s[i] && i < 127) { d[i] = s[i]; i++; } d[i] = 0; }

#include "normpath.h"
static int nargs(const char *s) { int n = 0; while (*s) { while (*s == ' ') s++; if (!*s) break; n++; while (*s && *s != ' ') s++; } return n; }

static int run_andor(char *seg, char *cwd);
static int run_input_line(char *line, char *cwd);
static int run_for(char *line, char *cwd);
static int run_case(char *line, char *cwd);
static long sh_do_assign(const char *e);
static int run_while(char *line, char *cwd);
static int run_until(char *line, char *cwd);
static void source_file(const char *fn, char *cwd, int silent);

static int hexval(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static char *slurp(const char *name, long *len) {
    sh_unprot_buf((char *)name);
    unsigned long cap = 65536;
    char *b = malloc(cap);
    long n = b ? sys_readfile(name, b, cap - 1) : -1;
    while (b && n == (long)(cap - 1) && cap < (32UL << 20)) {
        cap <<= 1; free(b); b = malloc(cap);
        if (b) n = sys_readfile(name, b, cap - 1);
    }
    if (!b || n < 0 || n == (long)(cap - 1)) { free(b); *len = -1; g_status = 1; return 0; }
    b[n] = 0; *len = n; return b;
}

static void run_js(const char *source) {
    unsigned long len = 0;
    while (source[len]) len++;
    long pid = sys_writefile("JSIN.JS", source, len) < 0 ? -1 : sys_fork();
    if (pid == 0) { sys_exec("jsrun", 0); sys_exit(1); }
    if (pid < 0) { perr("js: could not start jsrun\n"); return; }
    int status = 0;
    sys_waitpid((int)pid, &status);
    char *out = malloc(1u << 20);
    if (!out) { perr("js: out of memory\n"); return; }
    long n = sys_readfile("JSOUT.TXT", out, (1u << 20) - 1);
    out[n < 0 ? 0 : n] = 0;
    print(out);
    free(out);
}
static void grep_emit(const char *name, int fcount, int nn, int lno, const char *linetext, char sep) {
    char s2[3] = { sep, ' ', 0 };
    if (fcount > 1) print(name);
    if (fcount > 1 && nn) { char s1[2] = { sep, 0 }; print(s1); }
    if (nn) { char ln_[12]; itoa_simple(lno, ln_); print(ln_); }
    if (fcount > 1 || nn) print(s2); else print("  ");
    print(linetext); print("\n");
}

static int b64v(char c) {
    if (c >= 'A' && c <= 'Z') return c - 'A';
    if (c >= 'a' && c <= 'z') return c - 'a' + 26;
    if (c >= '0' && c <= '9') return c - '0' + 52;
    if (c == '+') return 62;
    if (c == '/') return 63;
    return -1;
}
static void printl(long v) {
    char t[24]; int i = 0;
    unsigned long u = v < 0 ? -(unsigned long)v : (unsigned long)v;
    if (v < 0) print("-");
    if (!u) t[i++] = '0';
    while (u) { t[i++] = (char)('0' + u % 10); u /= 10; }
    char o[24]; int j = 0;
    while (i) o[j++] = t[--i];
    o[j] = '\0'; print(o);
}

static void print_base(unsigned long n, int base) {
    const char *dgt = "0123456789abcdef";
    char t[72]; int i = 0;
    if (!n) t[i++] = '0';
    while (n) { t[i++] = dgt[n % (unsigned)base]; n /= (unsigned)base; }
    char o[72]; int j = 0;
    while (i) o[j++] = t[--i];
    o[j] = '\0'; print(o);
}
static unsigned shell_rng = 0;
static unsigned char rng_cache[256];
static int rng_pos = (int)sizeof(rng_cache);
static int rng_hw  = 1;
static unsigned shroll(void) {
    if (rng_hw) {
        if (rng_pos > (int)sizeof(rng_cache) - 4) {
            if (sys_getrandom(rng_cache, sizeof rng_cache) == (long)sizeof rng_cache) rng_pos = 0;
            else rng_hw = 0;
        }
        if (rng_hw) {
            unsigned v = (unsigned)rng_cache[rng_pos] | ((unsigned)rng_cache[rng_pos+1] << 8) |
                         ((unsigned)rng_cache[rng_pos+2] << 16) | ((unsigned)rng_cache[rng_pos+3] << 24);
            rng_pos += 4;
            return v;
        }
    }
    if (!shell_rng) {
        char tb[40]; long tn = sys_time(tb, sizeof(tb));
        shell_rng = 0x2545F491u;
        for (long i = 0; i < tn; i++) shell_rng = shell_rng * 31u + (unsigned char)tb[i];
        if (!shell_rng) shell_rng = 12345u;
    }
    shell_rng ^= shell_rng << 13; shell_rng ^= shell_rng >> 17; shell_rng ^= shell_rng << 5;
    return shell_rng;
}

static void print_cal_week(const char *line) {
    for (int i = 0; line[i]; ) {
        if (line[i] == '>') {
            sys_setcolor(4);
            char cell[4] = { ' ', line[i+1], line[i+2], 0 };
            print(cell); sys_setcolor(0); i += 3;
        } else { char c[2] = { line[i], 0 }; print(c); i++; }
    }
    print("\n");
}
static void cmd_cal_ym(int y, int m, int today) {
    if (m < 1 || m > 12) { perr("cal: bad date\n"); return; }

    static const int mdays[] = { 31,28,31,30,31,30,31,31,30,31,30,31 };
    int dim = mdays[m-1];
    if (m == 2 && ((y%4==0 && y%100!=0) || y%400==0)) dim = 29;

    static const int tt[] = { 0,3,2,5,0,3,5,1,4,6,2,4 };
    int yy = y - (m < 3);
    int dow = (yy + yy/4 - yy/100 + yy/400 + tt[m-1] + 1) % 7;

    static const char *mn[] = { "January","February","March","April","May","June",
        "July","August","September","October","November","December" };
    char yb[8]; itoa_simple(y, yb);
    print("    "); print(mn[m-1]); print(" "); print(yb); print("\n");
    print(" Su Mo Tu We Th Fr Sa\n");
    char line[32]; int p = 0;
    for (int i = 0; i < dow; i++) { line[p++]=' '; line[p++]=' '; line[p++]=' '; }
    for (int d = 1; d <= dim; d++) {
        line[p++] = (d == today) ? '>' : ' ';
        line[p++] = (d < 10) ? ' ' : (char)('0' + d/10);
        line[p++] = (char)('0' + d%10);
        if ((dow + d) % 7 == 0) { line[p] = 0; print_cal_week(line); p = 0; }
    }
    if (p) { line[p] = 0; print_cal_week(line); }
}
static void cmd_cal(void) {
    char t[24];
    sys_time(t, sizeof(t));
    int y = (t[0]-'0')*1000 + (t[1]-'0')*100 + (t[2]-'0')*10 + (t[3]-'0');
    int m = (t[5]-'0')*10 + (t[6]-'0');
    int today = (t[8]-'0')*10 + (t[9]-'0');
    cmd_cal_ym(y, m, today);
}

static struct { char name[24], val[160]; } g_vars[24];
static int g_nvars;
static const char *vget(const char *n, int nl){
    for (int i=0;i<g_nvars;i++){ int j=0; while(j<nl && g_vars[i].name[j] && g_vars[i].name[j]==n[j]) j++;
        if (j==nl && g_vars[i].name[j]==0) return g_vars[i].val; }
    return 0;
}
static long sh_var(const char *name, int len){ const char *v = vget(name, len); return v ? sh_str2long(v) : 0; }
static void vset(const char *n, int nl, const char *v){
    if (nl<1) return; if (nl>23) nl=23;
    int slot=-1;
    for (int i=0;i<g_nvars && slot<0;i++){ int j=0; while(j<nl && g_vars[i].name[j]==n[j]) j++; if (j==nl && g_vars[i].name[j]==0) slot=i; }
    if (slot<0){ if (g_nvars>=24) return; slot=g_nvars++; int k=0; for(;k<nl;k++) g_vars[slot].name[k]=n[k]; g_vars[slot].name[k]=0; }
    int k=0; for(;v[k] && k<159;k++) g_vars[slot].val[k]=v[k]; g_vars[slot].val[k]=0;
}
static void vunset(const char *n){
    int nl=0; while(n[nl] && n[nl]!=' ') nl++;
    for (int i=0;i<g_nvars;i++){ int j=0; while(j<nl && g_vars[i].name[j]==n[j]) j++;
        if (j==nl && g_vars[i].name[j]==0){ g_vars[i]=g_vars[--g_nvars]; return; } }
}

static struct { char name[16], val[160]; } g_alias[16];
static int g_nalias;
static const char *alias_get(const char *n, int nl){
    for (int i=0;i<g_nalias;i++){ int j=0; while(j<nl && g_alias[i].name[j] && g_alias[i].name[j]==n[j]) j++;
        if (j==nl && g_alias[i].name[j]==0) return g_alias[i].val; }
    return 0;
}
static void alias_set(const char *n, int nl, const char *v){
    if (nl<1) return; if (nl>15) nl=15;
    int slot=-1;
    for (int i=0;i<g_nalias && slot<0;i++){ int j=0; while(j<nl && g_alias[i].name[j]==n[j]) j++; if (j==nl && g_alias[i].name[j]==0) slot=i; }
    if (slot<0){ if (g_nalias>=16) return; slot=g_nalias++; int k=0; for(;k<nl;k++) g_alias[slot].name[k]=n[k]; g_alias[slot].name[k]=0; }
    int k=0; for(;v[k] && k<159;k++) g_alias[slot].val[k]=v[k]; g_alias[slot].val[k]=0;
}
static void alias_del(const char *n){
    int nl=0; while(n[nl] && n[nl]!=' ') nl++;
    for (int i=0;i<g_nalias;i++){ int j=0; while(j<nl && g_alias[i].name[j]==n[j]) j++;
        if (j==nl && g_alias[i].name[j]==0){ g_alias[i]=g_alias[--g_nalias]; return; } }
}
static struct { char name[24], body[256]; } g_func[16];
static int g_nfunc, g_func_depth;
static struct { char name[24], val[160]; char had; } g_localsave[64];
static int g_nlocalsave;
static const char *func_get(const char *n, int nl){
    for (int i=0;i<g_nfunc;i++){ int j=0; while(j<nl && g_func[i].name[j] && g_func[i].name[j]==n[j]) j++;
        if (j==nl && g_func[i].name[j]==0) return g_func[i].body; }
    return 0;
}
static void func_set(const char *n, int nl, const char *body){
    if (nl<1) return;
    if (nl>23) nl=23;
    int slot=-1;
    for (int i=0;i<g_nfunc && slot<0;i++){ int j=0; while(j<nl && g_func[i].name[j]==n[j]) j++; if (j==nl && g_func[i].name[j]==0) slot=i; }
    if (slot<0){ if (g_nfunc>=16) return; slot=g_nfunc++; int k=0; for(;k<nl;k++) g_func[slot].name[k]=n[k]; g_func[slot].name[k]=0; }
    int k=0; for(;body[k] && k<255;k++) g_func[slot].body[k]=body[k]; g_func[slot].body[k]=0;
}
static int sh_laststatus(void){ return g_status < 0 ? 0 : g_status; }
#include "shexpand.h"

static int expand_tilde(const char *src, char *dst, int cap){
    int has=0; for (int i=0;src[i];i++) if (src[i]=='~'){ has=1; break; }
    if (!has) return 0;
    int o=0, atword=1;
    for (int i=0; src[i] && o<cap-1; ){
        char c=src[i];
        if (c=='~' && atword){
            char n=src[i+1];
            if (n=='/' || n==0 || n==' ' || n=='\t' || n==':'){
                dst[o++]='/';
                i++;
                if (n=='/') i++;
                atword=0;
                continue;
            }
        }
        atword = (c==' '||c=='\t');
        dst[o++]=c; i++;
    }
    dst[o]=0; return 1;
}

static int ext_eq(const char *e, int el, const char *s) {
    int sl = 0; while (s[sl]) sl++;
    if (el != sl) return 0;
    for (int k = 0; k < el; k++) { char c = e[k]; if (c >= 'a' && c <= 'z') c -= 32; if (c != s[k]) return 0; }
    return 1;
}
static int ls_color(const char *name, int len) {
    if (len > 0 && name[len-1] == '/') return 6;
    int dot = -1; for (int k = 0; k < len; k++) if (name[k] == '.') dot = k;
    if (dot < 0) return 0;
    const char *e = name + dot + 1; int el = len - dot - 1;
    if (ext_eq(e,el,"ELF")||ext_eq(e,el,"SH")) return 9;
    if (ext_eq(e,el,"PNG")||ext_eq(e,el,"JPG")||ext_eq(e,el,"GIF")||ext_eq(e,el,"BMP")||ext_eq(e,el,"SVG")) return 5;
    if (ext_eq(e,el,"ZIP")||ext_eq(e,el,"GZ")||ext_eq(e,el,"TGZ")||ext_eq(e,el,"TAR")||ext_eq(e,el,"PAK")||ext_eq(e,el,"WAD")) return 2;
    if (ext_eq(e,el,"WAV")) return 4;
    if (ext_eq(e,el,"C")||ext_eq(e,el,"H")||ext_eq(e,el,"JS")) return 3;
    if (ext_eq(e,el,"NES")||ext_eq(e,el,"GB")) return 7;
    return 0;
}
static void print_ls_colored(const char *buf) {
    char seg[128];
    int i = 0;
    while (buf[i]) {
        int ne = i; while (buf[ne] && buf[ne] != ' ' && buf[ne] != '\n') ne++;
        sys_setcolor(ls_color(buf + i, ne - i));
        { int n = 0; for (int k = i; k < ne && n < 127; k++) seg[n++] = buf[k]; seg[n] = 0; print(seg); }
        int k = ne; while (buf[k] && buf[k] != '\n') k++;
        sys_setcolor(8);
        { int n = 0; for (int j = ne; j < k && n < 127; j++) seg[n++] = buf[j]; seg[n] = 0; print(seg); }
        sys_setcolor(0);
        if (buf[k] == '\n') { print("\n"); k++; }
        i = k;
    }
}
static void print_tree_colored(const char *buf) {
    char seg[160];
    int i = 0;
    while (buf[i]) {
        int eol = i; while (buf[eol] && buf[eol] != '\n') eol++;
        int ns = i;
        while (ns < eol) { char c = buf[ns]; if ((c>='A'&&c<='Z')||(c>='a'&&c<='z')||(c>='0'&&c<='9')||c=='_'||c=='.'||c=='/') break; ns++; }
        if (ns > i) { sys_setcolor(8); int n=0; for (int k=i;k<ns&&n<159;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(ls_color(buf + ns, eol - ns));
        { int n=0; for (int k=ns;k<eol&&n<159;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(0);
        if (buf[eol] == '\n') { print("\n"); eol++; }
        i = eol;
    }
}
static int pfx(const char *s, int sl, const char *m) {
    int ml = 0; while (m[ml]) ml++; if (ml > sl) return 0;
    for (int k = 0; k < ml; k++) if (s[k] != m[k]) return 0;
    return 1;
}
static void print_ps_colored(const char *buf) {
    char seg[160]; int i = 0;
    while (buf[i]) {
        int eol = i; while (buf[eol] && buf[eol] != '\n') eol++;
        int p = i; while (p < eol && buf[p] == ' ') p++;
        while (p < eol && buf[p] != ' ') p++;
        while (p < eol && buf[p] == ' ') p++;
        int ss = p; while (p < eol && buf[p] != ' ') p++;
        { int n=0; for (int k=i;k<ss&&n<159;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        int sl = p - ss;
        int col = pfx(buf+ss,sl,"run") ? 9 : pfx(buf+ss,sl,"rea") ? 4
                : (pfx(buf+ss,sl,"blo")||pfx(buf+ss,sl,"sle")||pfx(buf+ss,sl,"wai")) ? 3
                : (pfx(buf+ss,sl,"sto")||pfx(buf+ss,sl,"zom")||pfx(buf+ss,sl,"dea")) ? 2 : 0;
        sys_setcolor(col);
        { int n=0; for (int k=ss;k<p&&n<159;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(0);
        { int n=0; for (int k=p;k<eol&&n<159;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        if (buf[eol] == '\n') { print("\n"); eol++; }
        i = eol;
    }
}
static void print_lspci_colored(const char *buf) {
    char seg[200]; int i = 0;
    while (buf[i]) {
        int eol = i; while (buf[eol] && buf[eol] != '\n') eol++;
        int p = i; while (p < eol && buf[p] == ' ') p++;
        int b1 = p; while (p < eol && buf[p] != ' ') p++;
        { int n=0; for (int k=i;k<b1&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(4); { int n=0; for (int k=b1;k<p&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); } sys_setcolor(0);
        int w2 = p; while (p < eol && buf[p] == ' ') p++;
        int b2 = p; while (p < eol && buf[p] != ' ') p++;
        { int n=0; for (int k=w2;k<b2&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(3); { int n=0; for (int k=b2;k<p&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); } sys_setcolor(0);
        { int n=0; for (int k=p;k<eol&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        if (buf[eol] == '\n') { print("\n"); eol++; }
        i = eol;
    }
}
static void perr(const char *s) { sys_setcolor(2); print(s); sys_setcolor(0); }
static void helpline(const char *s) {
    int c = 0; while (s[c] && s[c] != ':' && s[c] != ' ') c++;
    if (s[0] != ' ' && s[c] == ':') {
        sys_setcolor(4);
        char lab[16]; int n = 0; for (int k = 0; k <= c && n < 15; k++) lab[n++] = s[k]; lab[n] = 0;
        print(lab); sys_setcolor(0); print(s + c + 1);
    } else print(s);
}
static void print_firsttok_cyan(const char *buf) {
    char seg[200]; int i = 0;
    while (buf[i]) {
        int eol = i; while (buf[eol] && buf[eol] != '\n') eol++;
        int p = i; while (p < eol && buf[p] == ' ') p++;
        int t = p; while (p < eol && buf[p] != ' ') p++;
        { int n=0; for (int k=i;k<t&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(4); { int n=0; for (int k=t;k<p&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); } sys_setcolor(0);
        { int n=0; for (int k=p;k<eol&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        if (buf[eol]=='\n') { print("\n"); eol++; }
        i = eol;
    }
}

static void print_indented_ls(const char *buf) {
    char seg[200]; int i = 0;
    while (buf[i]) {
        int eol = i; while (buf[eol] && buf[eol] != '\n') eol++;
        int ns = i; while (ns < eol && buf[ns] == ' ') ns++;
        int ne = ns; while (ne < eol && buf[ne] != ' ') ne++;
        sys_setcolor(ls_color(buf + ns, ne - ns));
        { int n=0; for (int k=i;k<ne&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(8);
        { int n=0; for (int k=ne;k<eol&&n<199;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); }
        sys_setcolor(0);
        if (buf[eol] == '\n') { print("\n"); eol++; }
        i = eol;
    }
}

static void print_usage_bar(long used, long total) {
    if (total <= 0) return;
    if (used < 0) used = 0; if (used > total) used = total;
    int pct  = (int)((used * 100) / total);
    int fill = (int)((used * 20 + total / 2) / total);
    int bc   = pct >= 90 ? 2 : (pct >= 70 ? 3 : 9);
    print("      [");
    sys_setcolor(bc); for (int c = 0; c < fill; c++) print("#");
    sys_setcolor(8);  for (int c = fill; c < 20; c++) print("-");
    sys_setcolor(0);  print("] ");
    sys_setcolor(bc); printl(pct); print("%"); sys_setcolor(0); print(" used\n");
}

static void print_dmesg_colored(const char *buf) {
    char seg[256]; int i = 0;
    while (buf[i]) {
        int eol = i; while (buf[eol] && buf[eol] != '\n') eol++;
        int lb = -1, rb = -1;
        for (int k = i; k < eol && k < i + 10; k++) if (buf[k] == '[') { lb = k; break; }
        if (lb >= 0) for (int k = lb + 1; k < eol; k++) if (buf[k] == ']') { rb = k; break; }
        if (lb >= 0 && rb > lb + 1) {
            int t = lb + 1; while (t < rb && buf[t] == ' ') t++;
            const char *p = buf + t; int rem = rb - t; int col = 6;
            if      (rem >= 2 && p[0]=='o' && p[1]=='k')                     col = 9;
            else if (rem >= 4 && p[0]=='w'&&p[1]=='a'&&p[2]=='r'&&p[3]=='n') col = 3;
            else if (rem >= 3 && p[0]=='e'&&p[1]=='r'&&p[2]=='r')            col = 2;
            else if (rem >= 4 && p[0]=='f'&&p[1]=='a'&&p[2]=='i'&&p[3]=='l') col = 2;
            int n=0; for (int k=i;k<lb&&n<255;k++) seg[n++]=buf[k]; seg[n]=0; print(seg);
            sys_setcolor(col); n=0; for (int k=lb;k<=rb&&n<255;k++) seg[n++]=buf[k]; seg[n]=0; print(seg); sys_setcolor(0);
            n=0; for (int k=rb+1;k<eol&&n<255;k++) seg[n++]=buf[k]; seg[n]=0; print(seg);
        } else {
            int n=0; for (int k=i;k<eol&&n<255;k++) seg[n++]=buf[k]; seg[n]=0; print(seg);
        }
        if (buf[eol] == '\n') { print("\n"); eol++; }
        i = eol;
    }
}

static int sh_test_file(char op, const char *path, const char *cwd) {
    char b; long rf = sys_readfile(path, &b, 1);
    int isdir = 0; if (sys_chdir(path) >= 0) { isdir = 1; sys_chdir((char *)cwd); }
    switch (op) {
        case 'd': return isdir;
        case 'e': return (rf >= 0) || isdir;
        case 'f': return (rf >= 0) && !isdir;
        case 's': return (rf >= 1) && !isdir;
        case 'r': case 'w': case 'x': return (rf >= 0) || isdir;
    }
    return 0;
}

static void ls_long_entry(const char *name, int human) {
    int nl = 0; while (name[nl]) nl++;
    struct statx st;
    if (sys_statx(name, &st) != 0) { print(name); print("\n"); return; }
    char modes[12], tbuf[20]; ls_mode_str(st.stx_mode, modes); ls_fmt_time(st.stx_mtime, tbuf);
    char sizb[24]; int sl = 0;
    if (human) { ls_human_size(st.stx_size, sizb); while (sizb[sl]) sl++; }
    else { unsigned long v = st.stx_size; char tmp[24]; int ti = 0; if (!v) tmp[ti++] = '0'; while (v) { tmp[ti++] = '0' + (int)(v % 10); v /= 10; } while (ti) sizb[sl++] = tmp[--ti]; sizb[sl] = 0; }
    print(modes); print(" "); printl((long)st.stx_nlink); print(" ");
    for (int s = sl; s < 8; s++) print(" ");
    sys_setcolor(8); print(sizb); print(" "); print(tbuf); print("  ");
    sys_setcolor(ls_color(name, nl)); print(name); sys_setcolor(0); print("\n");
}

static void ls_print_dir(const char *dir, int longfmt, int human, int sortkey, int reverse, char *cwd) {
    if (dir && dir[0] && sys_chdir(dir) < 0) { perr("ls: no such directory: "); print(dir); print("\n"); g_status = 1; return; }
    char buf[8192]; sys_list(buf, sizeof buf);
    if (!longfmt && !sortkey && !reverse) { print_ls_colored(buf); if (dir && dir[0]) sys_chdir(cwd); return; }
    static char sn[256][64]; static unsigned long sk[256]; int cnt = 0;
    int i = 0;
    while (buf[i] && cnt < 256) {
        int ne = i; while (buf[ne] && buf[ne] != ' ' && buf[ne] != '\n') ne++;
        if (ne > i) {
            int n = 0; for (int k = i; k < ne && n < 63; k++) sn[cnt][n++] = buf[k]; sn[cnt][n] = 0;
            sk[cnt] = 0;
            if (sortkey) { struct statx st; if (sys_statx(sn[cnt], &st) == 0) sk[cnt] = (sortkey == 1) ? st.stx_size : st.stx_mtime; }
            cnt++;
        }
        int k = ne; while (buf[k] && buf[k] != '\n') k++;
        i = (buf[k] == '\n') ? k + 1 : k;
    }
    if (sortkey) {
        for (int a = 1; a < cnt; a++) {
            unsigned long kk = sk[a]; char nm[64]; int z = 0; while (sn[a][z]) { nm[z] = sn[a][z]; z++; } nm[z] = 0;
            int b = a - 1;
            while (b >= 0 && sk[b] < kk) { sk[b+1] = sk[b]; int y = 0; while (sn[b][y]) { sn[b+1][y] = sn[b][y]; y++; } sn[b+1][y] = 0; b--; }
            sk[b+1] = kk; int y = 0; while (nm[y]) { sn[b+1][y] = nm[y]; y++; } sn[b+1][y] = 0;
        }
    }
    for (int idx = 0; idx < cnt; idx++) {
        int e = reverse ? (cnt - 1 - idx) : idx;
        if (longfmt) ls_long_entry(sn[e], human);
        else { int nl = 0; while (sn[e][nl]) nl++; sys_setcolor(ls_color(sn[e], nl)); print(sn[e]); sys_setcolor(0); print("\n"); }
    }
    if (dir && dir[0]) sys_chdir(cwd);
}

static int run_command(char *line, char *cwd) {
    g_status = 0;
    do {
        { int wl = 0; while (line[wl] && line[wl] != ' ') wl++;
          const char *fb = wl ? func_get(line, wl) : 0;
          if (fb && g_func_depth < 8) {
              char bc[256]; int bi = 0; while (fb[bi] && bi < 255) { bc[bi] = fb[bi]; bi++; } bc[bi] = 0;
              static const char pn1[11] = {'1','2','3','4','5','6','7','8','9','@','#'};
              char saved[11][160]; char had[11];
              for (int s = 0; s < 11; s++) {
                  char nm[2] = { pn1[s], 0 }; const char *ov = vget(nm, 1); had[s] = ov ? 1 : 0;
                  if (ov) { int k = 0; while (ov[k] && k < 159) { saved[s][k] = ov[k]; k++; } saved[s][k] = 0; }
              }
              const char *a = line + wl; while (*a == ' ') a++;
              vset("@", 1, a);
              int pn = 0;
              while (*a && pn < 9) {
                  char pname[2] = { (char)('1' + pn), 0 };
                  char pv[64]; int pi = 0; while (*a && *a != ' ' && pi < 63) pv[pi++] = *a++;
                  pv[pi] = 0; vset(pname, 1, pv);
                  while (*a == ' ') a++;
                  pn++;
              }
              for (int z = pn; z < 9; z++) { char pname[2] = { (char)('1' + z), 0 }; vset(pname, 1, ""); }
              { char cb[12]; itoa_simple(pn, cb); vset("#", 1, cb); }
              int localmark = g_nlocalsave;
              g_func_depth++; run_input_line(bc, cwd); g_func_depth--;
              g_returning = 0;
              while (g_nlocalsave > localmark) {
                  g_nlocalsave--;
                  if (g_localsave[g_nlocalsave].had) vset(g_localsave[g_nlocalsave].name, (int)ustrlen(g_localsave[g_nlocalsave].name), g_localsave[g_nlocalsave].val);
                  else vunset(g_localsave[g_nlocalsave].name);
              }
              for (int s = 0; s < 11; s++) {
                  char nm[2] = { pn1[s], 0 };
                  if (had[s]) vset(nm, 1, saved[s]); else vunset(nm);
              }
              continue;
          } }
        if (line[0] == '_' || (line[0] >= 'a' && line[0] <= 'z') || (line[0] >= 'A' && line[0] <= 'Z')) {
            int k = 1;
            while (line[k] == '_' || (line[k] >= 'a' && line[k] <= 'z') || (line[k] >= 'A' && line[k] <= 'Z') || (line[k] >= '0' && line[k] <= '9')) k++;
            if (line[k] == '=') { sh_unprot_buf(line + k + 1); vset(line, k, line + k + 1); continue; }
        }
        if (line[0] == '\0') {
            continue;
        } else if (streq(line, "help")) {
            helpline("files:  ls cat head tail sort[-nrufkt] nl tac uniq[-cdu] cut[-c/-f] cmp<f1 f2> paste[-d]<f1 f2> comm<f1 f2> diff<f1 f2> edit write rm cp mv mkdir[-p] touch ln<-s tgt link> cd pwd basename<p [suf]> dirname<p> tree find grep[-incvelo,-A/B/C,regex] sed<'s/RE/REPL/gi'> file<n> hexdump hexedit<file> strings<file> unhex<hex> gzip<f> gunzip<f.gz> unzip<f.zip> tar<f.tgz> wc[-lwcL] tr fold seq[a b c] printf<fmt args> sleep<n> tee<f> xargs<cmd>\n");
            helpline("net:    get<url> headers<url> wget<url file> browse<url> wsget<ws://url [msg]> wsserve[ port] (WebSocket client/server)\n");
            print("        ping[<host>] resolve<host> ifconfig dhcp (lease IP via DHCP) tftp get<remote [local]> httpd (serve HTTP on :80, then curl a host-forwarded port)\n");
            print("        fw (packet filter: 'fw drop in icmp', 'fw allow out tcp 80', 'fw flush'; bare 'fw' lists rules+hits)\n");
            print("        sntp / ntpdate (set the wall clock from pool.ntp.org over UDP)\n");
            helpline("crypto: sha1<file> sha256<file> sha512<file> crc32<file> genpass[ N] uuidgen crypt base64 unbase64<b64>\n");
            print("        cas store<file> (content-addressed store, SHA-256 key)  cas fetch<key>  cas (stats)\n");
            print("        run: apps run<prog> js<file>  jail<prog promise..> (sandbox a spawned app)\n");
            helpline("math:   factor<n> roll<NdM> seq<n> base<N> dec<0x..> roman<N> gcd<a b> primes<N> fib<N> fizzbuzz<N> stats<n..> size<bytes>\n");
            helpline("misc:   echo cal[ M Y] weekday<YYYYMMDD> dur<sec> date beep tone[ hz ms] play<f.wav> stop morse<text> unmorse<code> rev<text> rot13<text> ascii cowsay<text> fortune\n");
            print("        todo[ add T|done N|clear] clip[ file] wallpaper<file> mem ps top df uptime uname whoami hostname[ NAME] free id neofetch stat<path> fiemap<path> fallocate punch<path off len> dmesg measure lspci lsblk mount losetup<img> scores history clear reboot poweroff kill<pid> exit\n");
            helpline("kernel: run featuretest(every kernel feature)  smaps  rawkey(TTY raw mode)  clockgt  wss[ pid]\n");
            helpline("syntax: cmd1 | cmd2 (pipe)   cmd > file (write)   cmd >> file (append)   cmd < file (read)   $(cmd) (substitute)\n");
            print("        a && b (b if a ok)   a || b (b if a fails)   $? (last status)  true false\n");
            print("        source file (or '. file'): run shell commands from a file (# = comment)\n");
            print("        .SHRC in / is auto-run at shell start (put aliases/set/etc. there)\n");
            print("        read VAR: read a line of input into VAR (for interactive scripts)\n");
            print("        for V in WORDS; do CMDS; done   (loop: WORDS get glob/$var expansion)\n");
            print("        while COND; do CMDS; done   (loops while COND succeeds; Ctrl-C to stop)\n");
            print("        break / continue   (exit / skip to next iteration of the innermost loop)\n");
            print("        for ((i=0;i<N;i++)); do CMDS; done   (C-style loop)   (( expr ))  (arithmetic: i++, x=a*b; sets $?)\n");
            print("        if COND; then CMDS; [elif COND; then CMDS;]... [else CMDS;] fi   (status picks the branch)\n");
            print("        case WORD in PAT) CMDS;; PAT2|PAT3) CMDS;; *) CMDS;; esac   (glob-match dispatch)\n");
            print("        test/[ ]: A -eq/-ne/-lt/-gt/-le/-ge B, A =/!= B, -z/-n S, -e/-f F, ! EXPR\n");
            print("        alias name=value   unalias name   (shortcuts, expanded on the first word)\n");
            print("        name() { cmds; }   (define a function; call `name args` with $1..$9 $# $@ bound)\n");
            print("        return [N]         (from a function: stop it now, set $? to N)\n");
            print("        local NAME[=val]   (function-scoped variable; restored when the function returns)\n");
            print("        *.txt ? (glob)   cmd1 ; cmd2 (run both)   !! (repeat last command)\n");
            print("        NAME=val (or set NAME=val)  $NAME ${NAME} ${N:-def} ${N:+alt} ${#N} ${N#pfx} ${N%sfx}  $((expr))  unset NAME  env\n");
            helpline("edit:   arrows move  Home/End  Del  up/down=history  ^W/^U/^K=kill  ^C=cancel\n");
            print("        Tab completes a filename (longest common prefix); a 2nd Tab lists the matches\n");
        } else if (startswith(line, "set ") || startswith(line, "export ")) {
            const char *p = line + (line[1]=='x' ? 7 : 4); while (*p == ' ') p++;
            if (line[0]=='s' && (p[0]=='-' || p[0]=='+')) {
                int on = (p[0]=='-'); int ok = 1;
                for (const char *f = p + 1; *f && *f != ' '; f++) {
                    if (*f == 'x') g_xtrace = on;
                    else if (*f == 'e') g_errexit = on;
                    else { ok = 0; }
                }
                if (!ok) print("set: only -e/-x (and +e/+x) supported\n");
            } else {
                int nl = 0; while (p[nl] && p[nl] != '=' && p[nl] != ' ') nl++;
                if (p[nl] == '=' && nl > 0) { sh_unprot_buf((char *)p + nl + 1); vset(p, nl, p + nl + 1); }
                else print("usage: set NAME=value  (or set -x/+x)\n");
            }
        } else if (startswith(line, "local ")) {
            const char *p = line + 6;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                int nl = 0; while (p[nl] && p[nl] != '=' && p[nl] != ' ') nl++;
                if (nl == 0) { p++; continue; }
                char vbuf[160]; const char *val = ""; const char *vp = p + nl;
                if (*vp == '=') { int vi = 0; const char *q = vp + 1; while (*q && *q != ' ' && vi < 159) vbuf[vi++] = *q++; vbuf[vi] = 0; sh_unprot_buf(vbuf); val = vbuf; vp = q; }
                if (g_func_depth > 0 && g_nlocalsave < 64) {
                    const char *ov = vget(p, nl); int s = g_nlocalsave++;
                    int k = 0; for (; k < nl && k < 23; k++) g_localsave[s].name[k] = p[k];
                    g_localsave[s].name[k] = 0; g_localsave[s].had = ov ? 1 : 0;
                    if (ov) { int j = 0; while (ov[j] && j < 159) { g_localsave[s].val[j] = ov[j]; j++; } g_localsave[s].val[j] = 0; }
                }
                vset(p, nl, val);
                p = vp;
            }
        } else if (streq(line, "set") || streq(line, "env")) {
            for (int i = 0; i < g_nvars; i++) { sys_setcolor(4); print(g_vars[i].name); sys_setcolor(8); print("="); sys_setcolor(0); print(g_vars[i].val); print("\n"); }
            if (g_nvars == 0) print("(no variables set)\n");
        } else if (startswith(line, "read ")) {
            char *p = line + 5; while (*p == ' ') p++; sh_unprot_buf(p);
            char rb[256]; int got;
            if (g_reading) got = sh_read_next(rb, sizeof rb);
            else { readline(rb, sizeof rb); got = 1; }
            if (!got) g_status = 1;
            else {
                g_status = 0;
                const char *r = rb;
                while (*p) {
                    while (*p == ' ') p++;
                    if (!*p) break;
                    int nl = 0; while (p[nl] && p[nl] != ' ') nl++;
                    const char *next = p + nl; while (*next == ' ') next++;
                    while (*r == ' ' || *r == '\t') r++;
                    char val[256]; int vi = 0;
                    if (*next) {
                        while (*r && *r != ' ' && *r != '\t' && vi < 255) val[vi++] = *r++;
                    } else {
                        while (*r && vi < 255) val[vi++] = *r++;
                        while (vi > 0 && (val[vi-1] == ' ' || val[vi-1] == '\t')) vi--;
                    }
                    val[vi] = 0; vset(p, nl, val);
                    p += nl;
                }
            }
        } else if (startswith(line, "unset ")) {
            char *p = line + 6; while (*p == ' ') p++; sh_unprot_buf(p); vunset(p);
        } else if (streq(line, "ls")) {
            ls_print_dir(0, 0, 0, 0, 0, cwd);
        } else if (startswith(line, "ls ")) {
            const char *p = line + 3;
            int longfmt = 0, human = 0, sortkey = 0, reverse = 0;
            char paths[16][64]; int npath = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char tok[64]; int j = 0; while (*p && *p != ' ' && j < 63) tok[j++] = *p++; tok[j] = 0;
                if (tok[0] == '-' && tok[1]) { for (int k = 1; tok[k]; k++) { if (tok[k] == 'l') longfmt = 1; else if (tok[k] == 'h') human = 1; else if (tok[k] == 'S') sortkey = 1; else if (tok[k] == 't') sortkey = 2; else if (tok[k] == 'r') reverse = 1; } }
                else { sh_unprot_buf(tok); if (npath < 16) { int m = 0; while (tok[m] && m < 63) { paths[npath][m] = tok[m]; m++; } paths[npath][m] = 0; npath++; } }
            }
            if (npath == 0) ls_print_dir(0, longfmt, human, sortkey, reverse, cwd);
            else for (int i = 0; i < npath; i++) {
                if (sys_chdir(paths[i]) >= 0) {
                    sys_chdir(cwd);
                    if (npath > 1) { print(paths[i]); print(":\n"); }
                    ls_print_dir(paths[i], longfmt, human, sortkey, reverse, cwd);
                } else {
                    char b;
                    if (sys_readfile(paths[i], &b, 1) >= 0) { if (longfmt) ls_long_entry(paths[i], human); else { print(paths[i]); print("\n"); } }
                    else { perr("ls: no such file: "); print(paths[i]); print("\n"); g_status = 1; }
                }
            }
        } else if (startswith(line, "cat ")) {
            const char *p = line + 4; int any = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[64]; int i = 0;
                while (*p && *p != ' ' && i < 63) name[i++] = *p++;
                name[i] = '\0'; sh_unprot_buf(name); any = 1;
                long n; char *buf = slurp(name, &n);
                if (!buf) { perr("cat: no such file: "); print(name); print("\n"); }
                else { print(buf); free(buf); }
            }
            if (!any) print("usage: cat <file>...\n");
        } else if (startswith(line, "head ")) {
            const char *p = line + 5;
            while (*p == ' ') p++;
            int cnt = 20, bytes = 0;
            if (*p == '-' && p[1] == 'c') { bytes = 1; p += 2; while (*p == ' ') p++; cnt = 0; while (*p >= '0' && *p <= '9' && cnt < 100000000) cnt = cnt * 10 + (*p++ - '0'); if (cnt < 1) cnt = 20; while (*p == ' ') p++; }
            else if (*p == '-' && p[1] >= '0' && p[1] <= '9') { p++; cnt = 0; while (*p >= '0' && *p <= '9' && cnt < 100000000) cnt = cnt * 10 + (*p++ - '0'); if (cnt < 1) cnt = 20; while (*p == ' ') p++; }
            const char *cq = p; int fc = 0;
            while (*cq) { while (*cq == ' ') cq++; if (!*cq) break; fc++; while (*cq && *cq != ' ') cq++; }
            int any = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[64]; int j = 0;
                while (*p && *p != ' ' && j < 63) name[j++] = *p++;
                name[j] = '\0'; sh_unprot_buf(name); any = 1;
                long n; char *buf = slurp(name, &n);
                if (!buf) { perr("head: no such file: "); print(name); print("\n"); continue; }
                if (fc > 1) { print("==> "); print(name); print(" <==\n"); }
                int i;
                if (bytes) i = (int)(n < cnt ? n : cnt);
                else { i = 0; int lines = 0; for (; i < n && lines < cnt; i++) if (buf[i] == '\n') lines++; }
                buf[i] = '\0'; print(buf);
                if (i < n && !cap_active()) print("...\n");
                free(buf);
            }
            if (!any) print("usage: head <file>...\n");
        } else if (startswith(line, "patch ")) {
            const char *a = line + 6; while (*a == ' ') a++;
            char tgt[64]; int tl = 0; while (*a && *a != ' ' && tl < 63) tgt[tl++] = *a++; tgt[tl] = 0;
            while (*a == ' ') a++;
            char pf[64]; int pl = 0; while (*a && *a != ' ' && pl < 63) pf[pl++] = *a++; pf[pl] = 0;
            sh_unprot_buf(tgt); sh_unprot_buf(pf);
            if (!tgt[0] || !pf[0]) { print("usage: patch TARGET PATCHFILE  (apply a unified diff in place)\n"); g_status = 2; }
            else {
                long tn, pn; char *tb = slurp(tgt, &tn);
                if (!tb) { perr("patch: no such file: "); print(tgt); print("\n"); g_status = 1; }
                else {
                    char *pb = slurp(pf, &pn);
                    if (!pb) { perr("patch: no such file: "); print(pf); print("\n"); free(tb); g_status = 1; }
                    else {
                        tb[tn] = 0; pb[pn] = 0;
                        char *outp = (char *)malloc((unsigned long)(tn + pn + 16));
                        if (!outp) { print("patch: out of memory\n"); g_status = 1; }
                        else {
                            int r = patch_apply(tb, pb, outp, (int)(tn + pn + 16));
                            if (r < 0) { print("patch: a hunk does not match "); print(tgt); print(" -- not applied\n"); g_status = 1; }
                            else if (sys_writefile(tgt, outp, r) < 0) { perr("patch: write failed: "); print(tgt); print("\n"); g_status = 1; }
                            else { print("patched "); print(tgt); print("\n"); }
                            free(outp);
                        }
                        free(pb);
                    }
                    free(tb);
                }
            }
        } else if (startswith(line, "nl ")) {
            long n; char *buf = slurp(line + 3, &n);
            if (!buf) { perr("nl: no such file: "); print(line + 3); print("\n"); }
            else {
                int ln = 1, start = 0; char num[12];
                for (int i = 0; i < (int)n; i++) {
                    if (buf[i] == '\n') {
                        buf[i] = '\0';
                        itoa_simple(ln++, num);
                        print("  "); print(num); print("  "); print(buf + start); print("\n");
                        start = i + 1;
                    }
                }
                if (start < (int)n) {
                    buf[n] = '\0';
                    itoa_simple(ln, num);
                    print("  "); print(num); print("  "); print(buf + start); print("\n");
                }
                free(buf);
            }
        } else if (startswith(line, "tail ")) {
            const char *p = line + 5;
            while (*p == ' ') p++;
            int cnt = 20, bytes = 0;
            if (*p == '-' && p[1] == 'c') { bytes = 1; p += 2; while (*p == ' ') p++; cnt = 0; while (*p >= '0' && *p <= '9' && cnt < 100000000) cnt = cnt * 10 + (*p++ - '0'); if (cnt < 1) cnt = 20; while (*p == ' ') p++; }
            else if (*p == '-' && p[1] >= '0' && p[1] <= '9') { p++; cnt = 0; while (*p >= '0' && *p <= '9' && cnt < 100000000) cnt = cnt * 10 + (*p++ - '0'); if (cnt < 1) cnt = 20; while (*p == ' ') p++; }
            const char *cq = p; int fc = 0;
            while (*cq) { while (*cq == ' ') cq++; if (!*cq) break; fc++; while (*cq && *cq != ' ') cq++; }
            int any = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[64]; int j = 0;
                while (*p && *p != ' ' && j < 63) name[j++] = *p++;
                name[j] = '\0'; sh_unprot_buf(name); any = 1;
                long n; char *buf = slurp(name, &n);
                if (!buf) { perr("tail: no such file: "); print(name); print("\n"); continue; }
                if (fc > 1) { print("==> "); print(name); print(" <==\n"); }
                buf[n] = '\0';
                if (bytes) {
                    int start = (int)(n > cnt ? n - cnt : 0);
                    print(buf + start);
                } else {
                    int total = 0;
                    for (int i = 0; i < n; i++) if (buf[i] == '\n') total++;
                    if (n > 0 && buf[n - 1] != '\n') total++;
                    int skip = total > cnt ? total - cnt : 0;
                    int i = 0, sk = 0;
                    while (i < n && sk < skip) { if (buf[i++] == '\n') sk++; }
                    print(buf + i);
                }
                free(buf);
            }
            if (!any) print("usage: tail <file>...\n");
        } else if (startswith(line, "tac ")) {
            long n; char *buf = slurp(line + 4, &n);
            if (!buf) { perr("tac: no such file: "); print(line + 4); print("\n"); }
            else {
                buf[n] = 0;
                int cap = 1; for (long i = 0; i < n; i++) if (buf[i] == '\n') cap++;
                int *starts = malloc((unsigned long)cap * sizeof(int));
                if (!starts) perr("tac: out of memory\n");
                else {
                    int ns = 0; starts[ns++] = 0;
                    for (long i = 0; i < n; i++) if (buf[i] == '\n' && ns < cap) starts[ns++] = (int)(i + 1);
                    for (int k = ns - 1; k >= 0; k--) {
                        int s = starts[k]; if (s >= (int)n) continue;
                        int e = s; while (e < (int)n && buf[e] != '\n') e++;
                        char save = buf[e]; buf[e] = 0;
                        print(buf + s); print("\n");
                        buf[e] = save;
                    }
                    free(starts);
                }
                free(buf);
            }
        } else if (startswith(line, "uniq ")) {
            const char *fp = line + 5; int countf = 0, dflag = 0, uflag = 0;
            while (*fp == ' ') fp++;
            while (fp[0] == '-' && fp[1] && fp[1] != ' ') {
                int t, valid = 1;
                for (t = 1; fp[t] && fp[t] != ' '; t++) if (fp[t] != 'c' && fp[t] != 'd' && fp[t] != 'u') valid = 0;
                if (!valid) break;
                for (t = 1; fp[t] && fp[t] != ' '; t++) { if (fp[t] == 'c') countf = 1; else if (fp[t] == 'd') dflag = 1; else uflag = 1; }
                fp += t; while (*fp == ' ') fp++;
            }
            long n; char *buf = slurp(fp, &n);
            if (!buf) { perr("uniq: no such file: "); print(fp); print("\n"); }
            else {
                buf[n] = 0;
                int rs = -1, rl = 0, ls = 0, count = 0;
                for (long k = 0; k <= n; k++) {
                    if (k == n || buf[k] == '\n') {
                        int len = (int)(k - ls);
                        if (k == n && len == 0) break;
                        int same = (rs >= 0 && rl == len);
                        if (same) for (int j = 0; j < len; j++) if (buf[ls + j] != buf[rs + j]) { same = 0; break; }
                        if (same) count++;
                        else {
                            if (rs >= 0 && (dflag ? count > 1 : uflag ? count == 1 : 1)) {
                                char save = buf[rs + rl]; buf[rs + rl] = 0;
                                if (countf) { char cb[12]; itoa_simple(count, cb); print("  "); print(cb); print(" "); }
                                print(buf + rs); print("\n");
                                buf[rs + rl] = save;
                            }
                            rs = ls; rl = len; count = 1;
                        }
                        ls = (int)k + 1;
                    }
                }
                if (rs >= 0 && (dflag ? count > 1 : uflag ? count == 1 : 1)) {
                    char save = buf[rs + rl]; buf[rs + rl] = 0;
                    if (countf) { char cb[12]; itoa_simple(count, cb); print("  "); print(cb); print(" "); }
                    print(buf + rs); print("\n");
                    buf[rs + rl] = save;
                }
                free(buf);
            }
        } else if (startswith(line, "seq ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            long arg[3]; int na = 0;
            while (*p && na < 3) {
                int neg = 0; if (*p == '-') { neg = 1; p++; }
                if (*p < '0' || *p > '9') break;
                long v = 0; while (*p >= '0' && *p <= '9') v = v * 10 + (*p++ - '0');
                arg[na++] = neg ? -v : v;
                while (*p == ' ') p++;
            }
            long first = 1, incr = 1, last = 0;
            if (na == 1) last = arg[0];
            else if (na == 2) { first = arg[0]; last = arg[1]; }
            else if (na == 3) { first = arg[0]; incr = arg[1]; last = arg[2]; }
            if (na < 1 || na > 3 || incr == 0) { print("usage: seq [first [incr]] last\n"); }
            else {
                char num[16]; long cnt = 0;
                for (long v = first; (incr > 0) ? (v <= last) : (v >= last); v += incr) {
                    if (++cnt > 1000000) break;
                    itoa_simple((int)v, num); print(num); print("\n");
                }
            }
        } else if (startswith(line, "sort ")) {
            const char *fp = line + 5; int rev = 0, nsort = 0, uniq_f = 0, fold = 0, kf = 0; char sdelim = 0;
            while (*fp == ' ') fp++;
            while (fp[0] == '-' && fp[1] && fp[1] != ' ') {
                if (fp[1] == 'k') {
                    fp += 2; while (*fp == ' ') fp++;
                    kf = 0; while (*fp >= '0' && *fp <= '9') kf = kf * 10 + (*fp++ - '0');
                    if (kf < 1) kf = 1;
                    while (*fp == ' ') fp++;
                    continue;
                }
                if (fp[1] == 't') {
                    fp += 2; while (*fp == ' ') fp++;
                    if (*fp) sdelim = *fp++;
                    while (*fp == ' ') fp++;
                    continue;
                }
                int t, valid = 1;
                for (t = 1; fp[t] && fp[t] != ' '; t++) if (fp[t] != 'r' && fp[t] != 'n' && fp[t] != 'u' && fp[t] != 'f') valid = 0;
                if (!valid) break;
                for (t = 1; fp[t] && fp[t] != ' '; t++) { if (fp[t] == 'r') rev = 1; else if (fp[t] == 'n') nsort = 1; else if (fp[t] == 'u') uniq_f = 1; else fold = 1; }
                fp += t; while (*fp == ' ') fp++;
            }
            long n; char *buf = slurp(fp, &n);
            if (!buf) { perr("sort: no such file: "); print(fp); print("\n"); }
            else {
                buf[n] = '\0';
                int cap = 1; for (long i = 0; i < n; i++) if (buf[i] == '\n') cap++;
                char **lns = malloc((unsigned long)cap * sizeof(char *));
                if (!lns) perr("sort: out of memory\n");
                else {
                    int nl = 0; char *p = buf;
                    while (*p && nl < cap) {
                        lns[nl++] = p;
                        while (*p && *p != '\n') p++;
                        if (*p == '\n') *p++ = '\0';
                    }
                    for (int i = 1; i < nl; i++) {
                        char *key = lns[i]; int j = i - 1;
                        while (j >= 0) {
                            int cmp;
                            const char *ka = kf ? sort_field(lns[j], kf, sdelim) : lns[j];
                            const char *kb = kf ? sort_field(key, kf, sdelim) : key;
                            if (nsort) {
                                long va = sort_numval(ka), vb = sort_numval(kb);
                                cmp = (va < vb) ? -1 : (va > vb) ? 1 : 0;
                            } else if (fold) {
                                const char *a = ka, *b = kb;
                                while (*a && gr_lc(*a) == gr_lc(*b)) { a++; b++; }
                                cmp = (int)(unsigned char)gr_lc(*a) - (int)(unsigned char)gr_lc(*b);
                            } else {
                                const char *a = ka, *b = kb;
                                while (*a && *a == *b) { a++; b++; }
                                cmp = (int)(unsigned char)*a - (int)(unsigned char)*b;
                            }
                            if (rev) cmp = -cmp;
                            if (cmp <= 0) break;
                            lns[j+1] = lns[j]; j--;
                        }
                        lns[j+1] = key;
                    }
                    const char *prevl = 0;
                    for (int i = 0; i < nl; i++) {
                        if (uniq_f && prevl && (fold ? sort_foldeq(prevl, lns[i]) : streq(prevl, lns[i]))) continue;
                        print(lns[i]); print("\n");
                        prevl = lns[i];
                    }
                    free(lns);
                }
                free(buf);
            }
        } else if (startswith(line, "tr ")) {
            const char *p = line + 3; while (*p == ' ') p++;
            if (p[0] == '-' && p[1] == 'd' && p[2] == ' ') {
                p += 3; while (*p == ' ') p++;
                char del[128]; int dn = tr_expand(&p, del, 128);
                for (int z = 0; z < dn; z++) del[z] = SH_UNPROT(del[z]);
                while (*p == ' ') p++;
                long n; char *buf = slurp(p, &n);
                if (!buf) { perr("tr: no such file: "); print(p); print("\n"); }
                else {
                    long oi = 0;
                    for (long i = 0; i < n; i++) {
                        int drop = 0;
                        for (int j = 0; j < dn; j++) if (buf[i] == del[j]) { drop = 1; break; }
                        if (!drop) buf[oi++] = buf[i];
                    }
                    buf[oi] = 0; print(buf); free(buf);
                }
            } else if (p[0] == '-' && p[1] == 's' && p[2] == ' ') {
                p += 3; while (*p == ' ') p++;
                char sq[128]; int sn = tr_expand(&p, sq, 128);
                for (int z = 0; z < sn; z++) sq[z] = SH_UNPROT(sq[z]);
                while (*p == ' ') p++;
                long n; char *buf = slurp(p, &n);
                if (!buf) { perr("tr: no such file: "); print(p); print("\n"); }
                else {
                    long oi = 0; int prev_in = 0; char prev = 0;
                    for (long i = 0; i < n; i++) {
                        int in_set = 0;
                        for (int j = 0; j < sn; j++) if (buf[i] == sq[j]) { in_set = 1; break; }
                        if (in_set && prev_in && buf[i] == prev) continue;
                        buf[oi++] = buf[i]; prev_in = in_set; prev = buf[i];
                    }
                    buf[oi] = 0; print(buf); free(buf);
                }
            } else {
                char s1[128], s2[128];
                int n1 = tr_expand(&p, s1, 128); while (*p == ' ') p++;
                int n2 = tr_expand(&p, s2, 128); while (*p == ' ') p++;
                for (int z = 0; z < n1; z++) s1[z] = SH_UNPROT(s1[z]);
                for (int z = 0; z < n2; z++) s2[z] = SH_UNPROT(s2[z]);
                long n; char *buf = slurp(p, &n);
                if (!buf || n1 == 0 || n2 == 0) { print("usage: tr SET1 SET2 FILE  |  tr -d SET FILE  |  tr -s SET FILE   (SETs: chars or a-z ranges)\n"); if (buf) free(buf); }
                else {
                    buf[n] = 0;
                    for (long i = 0; i < n; i++)
                        for (int j = 0; j < n1; j++) if (buf[i] == s1[j]) { buf[i] = s2[j < n2 ? j : n2 - 1]; break; }
                    print(buf); free(buf);
                }
            }
        } else if (startswith(line, "sed ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            int inplace = 0;
            if (p[0] == '-' && p[1] == 'i' && (p[2] == ' ' || p[2] == 0)) { inplace = 1; p += 2; while (*p == ' ') p++; }
            char scr[256]; int sn = 0;
            while (*p && *p != ' ' && sn < (int)sizeof(scr) - 1) scr[sn++] = SH_UNPROT(*p++);
            scr[sn] = 0;
            while (*p == ' ') p++;
            char fname[160]; int fni = 0; { const char *fp = p; while (*fp && fni < 159) fname[fni++] = SH_UNPROT(*fp++); } fname[fni] = 0;
            while (fni > 0 && fname[fni-1] == ' ') fname[--fni] = 0;
            if (scr[0] != 's' || sn < 4) { print("usage: sed [-i] 's/RE/REPL/[gi]' [file]   (-i edits in place; RE: ^ $ . * [..] \\)\n"); g_status = 2; }
            else if (inplace && !fname[0]) { print("sed: -i needs a file\n"); g_status = 2; }
            else {
                char delim = scr[1];
                char re[160], repl[160]; int rn = 0, pn = 0;
                const char *q = scr + 2;
                while (*q && *q != delim && rn < (int)sizeof(re) - 2) {
                    if (*q == '\\' && q[1] == delim) { re[rn++] = delim; q += 2; }
                    else if (*q == '\\' && q[1]) { re[rn++] = '\\'; re[rn++] = q[1]; q += 2; }
                    else re[rn++] = *q++;
                }
                re[rn] = 0; if (*q == delim) q++;
                while (*q && *q != delim && pn < (int)sizeof(repl) - 2) {
                    if (*q == '\\' && q[1]) { repl[pn++] = '\\'; repl[pn++] = q[1]; q += 2; }
                    else repl[pn++] = *q++;
                }
                repl[pn] = 0; if (*q == delim) q++;
                int g = 0, ci = 0;
                for (; *q; q++) { if (*q == 'g') g = 1; else if (*q == 'i' || *q == 'I') ci = 1; }
                if (re[0] == '^') g = 0;
                long n; char *buf = slurp(p, &n);
                if (!buf) { perr("sed: no such file: "); print(p); print("\n"); g_status = 2; }
                else {
                    char *out = 0; long outlen = 0, outcap = 0;
                    long i = 0;
                    while (i < n) {
                        long ls = i; while (i < n && buf[i] != '\n') i++;
                        int had_nl = (i < n);
                        char saved = buf[i]; buf[i] = 0;
                        long osz = (i - ls + 1) * (pn + 2) + 64;
                        if (osz > (1L << 20)) osz = 1L << 20;
                        char *ob = malloc(osz);
                        if (ob) {
                            sed_sub(buf + ls, re, repl, g, ci, ob, osz);
                            if (inplace) {
                                long oblen = (long)ustrlen(ob), need = outlen + oblen + 2;
                                if (need > outcap) { outcap = need + (need >> 1) + 256; char *no = realloc(out, (unsigned long)outcap); if (no) out = no; }
                                if (out && outcap >= need) { for (long k = 0; k < oblen; k++) out[outlen++] = ob[k]; if (had_nl) out[outlen++] = '\n'; }
                            } else { print(ob); if (had_nl) print("\n"); }
                            free(ob);
                        } else if (!inplace && had_nl) print("\n");
                        buf[i] = saved;
                        if (!had_nl) break;
                        i++;
                    }
                    if (inplace) {
                        if (sys_writefile(fname, out ? out : "", (unsigned long)outlen) < 0) { perr("sed: cannot write: "); print(fname); print("\n"); g_status = 2; }
                        free(out);
                    }
                    free(buf);
                }
            }
        } else if (startswith(line, "fold ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            int w = 0;
            if (p[0] == '-' && p[1] == 'w') p += 2;
            while (*p >= '0' && *p <= '9') w = w * 10 + (*p++ - '0');
            while (*p == ' ') p++;
            if (w < 1) w = 60;
            if (w > 200) w = 200;
            long n; char *buf = slurp(p, &n);
            if (!buf) { perr("fold: no such file: "); print(p); print("\n"); }
            else {
                buf[n] = 0;
                char lbuf[202]; int li = 0, col = 0;
                for (long i = 0; i < n; i++) {
                    char c = buf[i];
                    if (c == '\n') { lbuf[li] = 0; print(lbuf); print("\n"); li = 0; col = 0; continue; }
                    lbuf[li++] = c; col++;
                    if (col >= w) { lbuf[li] = 0; print(lbuf); print("\n"); li = 0; col = 0; }
                }
                if (li > 0) { lbuf[li] = 0; print(lbuf); print("\n"); }
                free(buf);
            }
        } else if (startswith(line, "cut ")) {
            const char *p = line + 4;
            int mode = 0, nr = 0; int rfrom[8], rto[8], roe[8]; char delim = '\t';
            while (1) {
                while (*p == ' ') p++;
                if (*p != '-') break;
                char fl = p[1]; p += 2;
                if (fl == 'c' || fl == 'f') {
                    mode = fl; nr = 0;
                    for (;;) {
                        int rf = 0, rt = 0, oe = 0;
                        while (*p >= '0' && *p <= '9') { if (rf < 100000000) rf = rf * 10 + (*p - '0'); p++; }
                        if (*p == '-') { p++; if (*p >= '0' && *p <= '9') { while (*p >= '0' && *p <= '9') { if (rt < 100000000) rt = rt * 10 + (*p - '0'); p++; } } else oe = 1; }
                        else rt = rf;
                        if (rf < 1) rf = 1;
                        if (nr < 8) { rfrom[nr] = rf; rto[nr] = rt; roe[nr] = oe; nr++; }
                        if (*p == ',') p++; else break;
                    }
                } else if (fl == 'd') { if (*p) delim = SH_UNPROT(*p++); }
                else break;
            }
            while (*p == ' ') p++;
            if ((mode != 'c' && mode != 'f') || nr == 0) { print("usage: cut -cLIST <file>  |  cut -fLIST [-dX] <file>   (LIST: N, N-M, or 1,3-5; fields default to tab)\n"); }
            else {
                long n; char *buf = slurp(p, &n);
                if (!buf) { perr("cut: no such file: "); print(p); print("\n"); }
                else {
                    buf[n] = 0;
                    char out[256]; int oi = 0, col = 0, field = 1, dirty = 0, out_any = 0;
                    for (long k = 0; k < n; k++) {
                        char c = buf[k];
                        if (c == '\n') { out[oi] = 0; print(out); print("\n"); oi = 0; col = 0; field = 1; dirty = 0; out_any = 0; continue; }
                        dirty = 1;
                        if (mode == 'c') {
                            col++;
                            if (cut_sel(col, rfrom, rto, roe, nr) && oi < 255) out[oi++] = c;
                        } else if (c == delim) {
                            field++;
                            if (cut_sel(field, rfrom, rto, roe, nr) && out_any && oi < 255) out[oi++] = delim;
                        } else if (cut_sel(field, rfrom, rto, roe, nr) && oi < 255) {
                            out[oi++] = c; out_any = 1;
                        }
                    }
                    if (dirty) { out[oi] = 0; print(out); print("\n"); }
                }
                free(buf);
            }
        } else if (streq(line, "js") || startswith(line, "js ")) {
            static char src[8192];
            char *jsrc = src, *filesrc = 0;
            int have = 0;
            if (streq(line, "js")) {
                const char *demo =
                    "print(\"Hello from from-scratch JavaScript!\");\n"
                    "function fib(n){ return n<2 ? n : fib(n-1)+fib(n-2); }\n"
                    "var s=\"fib: \"; for (var i=0;i<12;i++) s+=fib(i)+\" \"; print(s);\n"
                    "var a=[3,1,2]; a.push(4); print(\"array: len \"+a.length+\" = [\"+a.join(\",\")+\"]\");\n"
                    "print(\"arrows: \"+[1,2,3,4,5].map(x=>x*x).filter(x=>x>4).join(\",\"));\n"
                    "var o={name:\"OS-DEV\", year:2026}; print(o.name+\" \"+o.year);\n"
                    "function fact(n){ return n<=1?1:n*fact(n-1); } print(\"6! = \"+fact(6));\n"
                    "print(\"2^10 = \"+(1<<10)+\", 17%5 = \"+(17%5));\n"
                    "class Money{ constructor(c){ this.c=c; } toString(){ return \"$\"+this.c; } }\n"
                    "print(\"toString: \"+new Money(42));\n"
                    "var temp={valueOf:function(){return 20;}}; print(\"valueOf: \"+(temp*2+5));\n"
                    "var dm=\"2026-06-18\".match(/(?<y>\\d+)-(?<mo>\\d+)/); print(\"regex groups: \"+dm.groups.y+\"/\"+dm.groups.mo);\n"
                    "print(\"json reviver: \"+JSON.parse('{\"n\":21}',function(k,v){return typeof v==\"number\"?v*2:v;}).n);\n";
                int i = 0; while (demo[i] && i < (int)sizeof(src) - 1) { src[i] = demo[i]; i++; } src[i] = 0;
                have = 1;
            } else if (startswith(line, "js -e ")) {
                const char *code = line + 6;
                int i = 0; while (code[i] && i < (int)sizeof(src) - 1) { src[i] = code[i]; i++; } src[i] = 0;
                have = 1;
            } else {
                sh_unprot_buf(line + 3);
                long n; filesrc = slurp(line + 3, &n);
                if (!filesrc) { perr("js: no such file: "); print(line + 3); print("\n"); }
                else { jsrc = filesrc; have = 1; }
            }
            if (have) {
                run_js(jsrc);
            }
            free(filesrc);
        } else if (streq(line, "beep")) {
            sys_beep(880, 150);
            print("beep!\n");
        } else if (startswith(line, "morse ")) {
            static const char *M[36] = {
                ".-","-...","-.-.","-..",".","..-.","--.","....","..",".---","-.-",".-..","--",
                "-.","---",".--.","--.-",".-.","...","-","..-","...-",".--","-..-","-.--","--..",
                "-----",".----","..---","...--","....-",".....","-....","--...","---..","----."
            };
            sh_unprot_buf(line + 6);
            for (const char *p = line + 6; *p; p++) {
                char c = *p;
                if (c >= 'A' && c <= 'Z') c += 32;
                const char *code = 0;
                if (c >= 'a' && c <= 'z') code = M[c - 'a'];
                else if (c >= '0' && c <= '9') code = M[26 + c - '0'];
                else if (c == ' ') { print("  "); sys_sleep(400); continue; }
                if (!code) continue;
                print(code); print(" ");
                for (const char *s = code; *s; s++) {
                    sys_beep(700, *s == '-' ? 240 : 80);
                    sys_sleep(80);
                }
                sys_sleep(150);
            }
            print("\n");
        } else if (startswith(line, "factor ")) {
            const char *q = line + 7; while (*q == ' ') q++;
            long n = 0; int any = 0;
            while (*q >= '0' && *q <= '9' && n < 900000000000000000L) { n = n * 10 + (*q - '0'); q++; any = 1; }
            if (!any || n < 2) { print("usage: factor <n>  (n >= 2)\n"); }
            else {
                printl(n); print(":");
                long m = n;
                while (m % 2 == 0) { print(" 2"); m /= 2; }
                for (long d = 3; d <= 3000000L && d <= m / d; d += 2)
                    while (m % d == 0) { print(" "); printl(d); m /= d; }
                if (m > 1) { print(" "); printl(m); }
                print("\n");
            }
        } else if (startswith(line, "roll ")) {
            const char *q = line + 5; while (*q == ' ') q++;
            int a = 0; while (*q >= '0' && *q <= '9' && a < 100000000) { a = a * 10 + (*q - '0'); q++; }
            int n, sides;
            if (*q == 'd' || *q == 'D') { q++; sides = 0; while (*q >= '0' && *q <= '9' && sides < 100000000) { sides = sides * 10 + (*q - '0'); q++; } n = a ? a : 1; }
            else { n = 1; sides = a; }
            if (n < 1) n = 1; if (n > 40) n = 40;
            if (sides < 2 || sides > 1000) { print("usage: roll NdM  (e.g. roll 2d6)\n"); }
            else {
                int total = 0; char nb[12]; print(" ");
                for (int i = 0; i < n; i++) { int r = (int)(shroll() % (unsigned)sides) + 1; total += r; itoa_simple(r, nb); print(nb); print(" "); }
                if (n > 1) { print(" total "); itoa_simple(total, nb); print(nb); }
                print("\n");
            }
        } else if (startswith(line, "rev ")) {
            char *t = line + 4; sh_unprot_buf(t);
            char r[128]; int len = 0; while (t[len] && len < 127) len++;
            for (int i = 0; i < len; i++) r[i] = t[len - 1 - i];
            r[len] = 0;
            print(r); print("\n");
        } else if (startswith(line, "seq ")) {
            const char *q = line + 4; while (*q == ' ') q++;
            int m = 0; while (*q >= '0' && *q <= '9' && m < 100000) { m = m * 10 + (*q - '0'); q++; }
            if (m < 1) print("usage: seq <n>  (prints 1..n)\n");
            else {
                if (m > 1000) m = 1000;
                char nb[12]; print(" ");
                for (int i = 1; i <= m; i++) { itoa_simple(i, nb); print(nb); print(" "); }
                print("\n");
            }
        } else if (streq(line, "todo") || startswith(line, "todo ")) {
            static char buf[16384];
            long n = sys_readfile("TODO.TXT", buf, sizeof(buf) - 1);
            if (n < 0) n = 0;
            buf[n] = 0;
            if (startswith(line, "todo add ")) {
                const char *t = line + 9; while (*t == ' ') t++;
                if (!*t) print("usage: todo add <text>\n");
                else {
                    int p = (int)n;
                    const char *pre = "[ ] ";
                    for (int i = 0; pre[i] && p < (int)sizeof(buf) - 2; i++) buf[p++] = pre[i];
                    for (; *t && p < (int)sizeof(buf) - 2; t++) buf[p++] = *t;
                    buf[p++] = '\n'; buf[p] = 0;
                    sys_writefile("TODO.TXT", buf, (unsigned long)p);
                    print("added.\n");
                }
            } else if (startswith(line, "todo done ")) {
                int target = 0; const char *d = line + 10; while (*d == ' ') d++;
                while (*d >= '0' && *d <= '9') target = target * 10 + (*d++ - '0');
                int item = 0, found = 0;
                for (int i = 0; i < (int)n; ) {
                    int ls = i; while (i < (int)n && buf[i] != '\n') i++;
                    if (++item == target && i - ls >= 3 && buf[ls] == '[' && buf[ls + 2] == ']') {
                        buf[ls + 1] = (buf[ls + 1] == 'x') ? ' ' : 'x';
                        found = 1;
                    }
                    if (i < (int)n) i++;
                }
                if (found) { sys_writefile("TODO.TXT", buf, (unsigned long)n); print("toggled.\n"); }
                else print("todo: no such item\n");
            } else if (streq(line, "todo clear")) {
                int w = 0;
                for (int i = 0; i < (int)n; ) {
                    int ls = i; while (i < (int)n && buf[i] != '\n') i++;
                    int le = i; if (i < (int)n) i++;
                    if (!(le - ls >= 3 && buf[ls] == '[' && buf[ls + 1] == 'x' && buf[ls + 2] == ']')) {
                        for (int j = ls; j < le; j++) buf[w++] = buf[j];
                        buf[w++] = '\n';
                    }
                }
                buf[w] = 0;
                sys_writefile("TODO.TXT", buf, (unsigned long)w);
                print("cleared completed items.\n");
            } else {
                if (n == 0) print("  (empty; add with: todo add <text>)\n");
                else {
                    int item = 0;
                    for (int i = 0; i < (int)n; ) {
                        int ls = i; while (i < (int)n && buf[i] != '\n') i++;
                        char save = buf[i]; buf[i] = 0;
                        char num[8]; itoa_simple(++item, num);
                        print("  "); print(num); print(". "); print(buf + ls); print("\n");
                        buf[i] = save;
                        if (i < (int)n) i++;
                    }
                }
            }
        } else if (streq(line, "ifconfig") || streq(line, "netinfo")) {
            char info[128];
            if (sys_netinfo(info, sizeof(info)) > 0) print(info);
            else print("ifconfig: unavailable\n");
        } else if (streq(line, "dhcp")) {
            print("dhcp: requesting a lease (DISCOVER -> OFFER -> REQUEST -> ACK)...\n");
            if (sys_dhcp() < 0) { print("dhcp: no response from a DHCP server\n"); g_status = 1; }
            else {
                print("dhcp: lease acquired. new configuration:\n");
                char info[128];
                if (sys_netinfo(info, sizeof(info)) > 0) print(info);
            }
        } else if (startswith(line, "tftp get ")) {
            const char *a = line + 9; while (*a == ' ') a++;
            char remote[96]; int j = 0; while (*a && *a != ' ' && j < 95) remote[j++] = *a++; remote[j] = 0; sh_unprot_buf(remote);
            while (*a == ' ') a++;
            char local[96]; int k = 0; while (*a && *a != ' ' && k < 95) local[k++] = *a++; local[k] = 0; sh_unprot_buf(local);
            unsigned long cap = 1u << 20; char *buf = malloc(cap);
            long n = buf ? sys_tftp(remote, buf, cap - 1) : -1;
            if (n < 0) { print("tftp: transfer failed (no server / not found / too big)\n"); g_status = 1; }
            else if (local[0]) {
                if (sys_writefile(local, buf, (unsigned long)n) < 0) { print("tftp: cannot write "); print(local); print("\n"); g_status = 1; }
                else { print("tftp: saved "); printl(n); print(" bytes to "); print(local); print("\n"); }
            } else { buf[n] = 0; print(buf); }
            free(buf);
        } else if (streq(line, "fw") || startswith(line, "fw ")) {
            if (streq(line, "fw")) {
                long n; char *b = slurp("/proc/fw", &n);
                if (b) { print(b); free(b); } else print("fw: unavailable\n");
            } else {
                const char *v = line + 3; while (*v == ' ') v++;
                if (sys_writefile("/proc/fw", v, ustrlen(v)) < 0) print("fw: bad rule (try: fw drop in icmp | fw allow out tcp 80 | fw flush)\n");
                else { long n; char *b = slurp("/proc/fw", &n); if (b) { print(b); free(b); } }
            }
        } else if (streq(line, "ping")) {
            long n = sys_ping();
            if (n < 0) print("ping: no network\n");
            else {
                char c[2] = { (char)('0' + (int)n), 0 };
                print("gateway 10.0.2.2: "); print(c); print("/3 replies\n");
            }
        } else if (startswith(line, "ping ")) {
            char host[64]; char *p = line + 5; while (*p == ' ') p++;
            int i = 0; while (*p && *p != ' ' && i < 63) host[i++] = *p++; host[i] = 0; sh_unprot_buf(host);
            if (host[0] == 0) { print("usage: ping <host>\n"); }
            else {
                char ip[40];
                if (sys_resolve(host, ip, sizeof(ip)) < 0) { perr("ping: cannot resolve "); print(host); print("\n"); }
                else {
                    for (int k = 0; ip[k]; k++) if (ip[k] == '\n') ip[k] = 0;
                    print("PING "); print(host); print(" ("); print(ip); print(") ...\n");
                    long n = sys_ping_host(host);
                    if (n < 0) print("ping: no route to host\n");
                    else { char c[2] = { (char)('0' + (int)n), 0 }; print(c); print("/3 echo replies\n"); }
                }
            }
        } else if (startswith(line, "resolve ")) {
            char ip[40]; sh_unprot_buf(line + 8);
            if (sys_resolve(line + 8, ip, sizeof(ip)) < 0) perr("resolve: failed\n");
            else { print(line + 8); print(" -> "); print(ip); }
        } else if (streq(line, "pwd")) {
            print(cwd); print("\n");
        } else if (streq(line, "true")) {
        } else if (streq(line, "false")) {
            g_status = 1;
        } else if (startswith(line, "test ") || (line[0] == '[' && line[1] == ' ')) {
            const char *p = line + (line[0] == '[' ? 1 : 4);
            char *av[16]; static char tok[256]; int ac = 0, ti = 0;
            while (*p && ac < 16) {
                while (*p == ' ') p++;
                if (!*p) break;
                if (ti >= 255) break;
                av[ac++] = tok + ti;
                while (*p && *p != ' ' && ti < 255) tok[ti++] = *p++;
                tok[ti++] = 0;
            }
            for (int i = 0; i < ac; i++) sh_unprot_buf(av[i]);
            if (line[0] == '[' && ac > 0 && streq(av[ac-1], "]")) ac--;
            g_status = sh_test_eval(av, ac, cwd) ? 0 : 1;
        } else if (streq(line, "alias")) {
            for (int i = 0; i < g_nalias; i++) { print(g_alias[i].name); print("='"); print(g_alias[i].val); print("'\n"); }
            if (!g_nalias) print("(no aliases)\n");
        } else if (startswith(line, "alias ")) {
            const char *p = line + 6; while (*p == ' ') p++;
            int nl = 0; while (p[nl] && p[nl] != '=' && p[nl] != ' ') nl++;
            if (p[nl] == '=' && nl > 0) { sh_unprot_buf((char *)p + nl + 1); alias_set(p, nl, p + nl + 1); }
            else { const char *v = alias_get(p, nl); if (v) { print(p); print("='"); print(v); print("'\n"); } else { print("alias: not set\n"); g_status = 1; } }
        } else if (startswith(line, "unalias ")) {
            char *p = line + 8; while (*p == ' ') p++; sh_unprot_buf(p); alias_del(p);
        } else if (streq(line, "clip")) {
            char cb[2048]; int n = sys_clip_get(cb, sizeof cb);
            if (n <= 0) print("(clipboard empty)\n");
            else { cb[n] = 0; print(cb); if (cb[n-1] != '\n') print("\n"); }
        } else if (startswith(line, "clip ")) {
            char *fn = line + 5; while (*fn == ' ') fn++; sh_unprot_buf(fn);
            long n; char *buf = slurp(fn, &n);
            if (!buf) { perr("clip: no such file: "); print(fn); print("\n"); }
            else {
                int len = (int)n; if (len > 2047) len = 2047;
                sys_clip_set(buf, len); free(buf);
                char nb[12]; itoa_simple(len, nb);
                print("copied "); print(nb); print(" bytes to clipboard\n");
            }
        } else if (startswith(line, "source ") || startswith(line, ". ")) {
            char fn[128]; const char *p = line + (line[0] == '.' ? 2 : 7);
            while (*p == ' ') p++;
            int fi = 0; while (*p && *p != ' ' && fi < 127) fn[fi++] = *p++; fn[fi] = 0; sh_unprot_buf(fn);
            source_file(fn, cwd, 0);
        } else if (startswith(line, "crypt ")) {
            char *p = line + 6, fn[32]; int i = 0;
            while (*p == ' ') p++;
            while (*p && *p != ' ' && i < 31) fn[i++] = *p++;
            fn[i] = 0; sh_unprot_buf(fn);
            while (*p == ' ') p++;
            sh_unprot_buf(p);
            if (fn[0] == 0 || *p == 0) print("usage: crypt <file> <pass>\n");
            else if (sys_crypt(fn, p) < 0) perr("crypt: failed\n");
            else { print("crypt: "); print(fn); print(" (run again to reverse)\n"); }
        } else if (startswith(line, "base64 -d ")) {
            char *q = line + 10; while (*q == ' ') q++;
            char src[64]; int si = 0; while (*q && *q != ' ' && si < 63) src[si++] = *q++; src[si] = 0; sh_unprot_buf(src);
            while (*q == ' ') q++;
            char dst[64]; int di = 0;
            if (*q) { while (*q && *q != ' ' && di < 63) dst[di++] = *q++; dst[di] = 0; sh_unprot_buf(dst); }
            else { dst[0]='O'; dst[1]='U'; dst[2]='T'; dst[3]=0; }
            long n = -1; char *inb = src[0] ? slurp(src, &n) : 0;
            char *outb = inb ? malloc((unsigned long)n + 1) : 0;
            if (!inb || !outb) print("base64: no such file (usage: base64 -d <file> [out])\n");
            else {
                unsigned acc = 0; int nbits = 0, op = 0;
                for (long i = 0; i < n; i++) {
                    char c = inb[i];
                    if (c == '\n' || c == '\r' || c == ' ' || c == '\t') continue;
                    if (c == '=') break;
                    int v = b64v(c); if (v < 0) break;
                    acc = (acc << 6) | (unsigned)v; nbits += 6;
                    if (nbits >= 8) { nbits -= 8; outb[op++] = (char)((acc >> nbits) & 0xff); }
                }
                if (sys_writefile(dst, outb, (unsigned long)op) < 0) perr("base64: write failed\n");
                else { char nb[12]; itoa_simple(op, nb); print("base64: wrote "); print(dst); print(" ("); print(nb); print(" bytes)\n"); }
            }
            free(inb); free(outb);
        } else if (startswith(line, "base64 ")) {
            char *a = line + 7; while (*a == ' ') a++;
            char fn[64]; int fi = 0; while (*a && *a != ' ' && fi < 63) fn[fi++] = *a++; fn[fi] = 0; sh_unprot_buf(fn);
            long n = -1; char *buf = fn[0] ? slurp(fn, &n) : 0;
            if (!buf) { print("base64: no such file\n"); }
            else {
                static const char *B =
                    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
                char ln[48]; int col = 0;
                for (long i = 0; i < n; i += 3) {
                    unsigned b0 = (unsigned char)buf[i];
                    unsigned b1 = (i+1 < n) ? (unsigned char)buf[i+1] : 0;
                    unsigned b2 = (i+2 < n) ? (unsigned char)buf[i+2] : 0;
                    ln[col++] = B[b0 >> 2];
                    ln[col++] = B[((b0 & 3) << 4) | (b1 >> 4)];
                    ln[col++] = (i+1 < n) ? B[((b1 & 15) << 2) | (b2 >> 6)] : '=';
                    ln[col++] = (i+2 < n) ? B[b2 & 63] : '=';
                    if (col >= 40) { ln[col] = '\n'; ln[col+1] = 0; print(ln); col = 0; }
                }
                if (col) { ln[col] = '\n'; ln[col+1] = 0; print(ln); }
                free(buf);
            }
        } else if (startswith(line, "sha1 ")) {
            const char *p = line + 5; int any = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char fn[64]; int j = 0; while (*p && *p != ' ' && j < 63) fn[j++] = *p++; fn[j] = 0; sh_unprot_buf(fn);
                any = 1; char hex[44];
                if (sys_sha1(fn, hex, sizeof hex) < 0) { print("sha1: no such file: "); print(fn); print("\n"); g_status = 1; }
                else { print("  "); print(hex); print("  "); print(fn); print("\n"); }
            }
            if (!any) print("usage: sha1 <file>...\n");
        } else if (startswith(line, "sha256 ")) {
            const char *p = line + 7; int any = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char fn[64]; int j = 0; while (*p && *p != ' ' && j < 63) fn[j++] = *p++; fn[j] = 0; sh_unprot_buf(fn);
                any = 1; char hex[72];
                if (sys_sha256(fn, hex, sizeof hex) < 0) { print("sha256: no such file: "); print(fn); print("\n"); g_status = 1; }
                else { print("  "); print(hex); print("  "); print(fn); print("\n"); }
            }
            if (!any) print("usage: sha256 <file>...\n");
        } else if (startswith(line, "sha512 ")) {
            const char *p = line + 7; int any = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char fn[64]; int j = 0; while (*p && *p != ' ' && j < 63) fn[j++] = *p++; fn[j] = 0; sh_unprot_buf(fn);
                any = 1; char hex[136];
                if (sys_sha512(fn, hex, sizeof hex) < 0) { print("sha512: no such file: "); print(fn); print("\n"); g_status = 1; }
                else { print("  "); print(hex); print("  "); print(fn); print("\n"); }
            }
            if (!any) print("usage: sha512 <file>...\n");
        } else if (streq(line, "cas") || startswith(line, "cas ")) {
            const char *p = streq(line, "cas") ? "" : line + 4;
            while (*p == ' ') p++;
            if (startswith(p, "store ")) {
                const char *f = p + 6; while (*f == ' ') f++;
                char fn[64]; int j = 0; while (f[j] && f[j] != ' ' && j < 63) { fn[j] = f[j]; j++; } fn[j] = 0;
                long n; char *buf = slurp(fn, &n);
                if (!buf) { perr("cas: no such file: "); print(fn); print("\n"); g_status = 1; }
                else {
                    unsigned char h[32];
                    if (sys_cas_store(buf, (unsigned long)n, h) < 0) { print("cas: store full\n"); g_status = 1; }
                    else {
                        static const char *HX = "0123456789abcdef";
                        char hex[66]; for (int i = 0; i < 32; i++) { hex[i*2] = HX[h[i] >> 4]; hex[i*2+1] = HX[h[i] & 15]; } hex[64] = '\n'; hex[65] = 0;
                        print(hex);
                    }
                    free(buf);
                }
            } else if (startswith(p, "fetch ")) {
                const char *hx = p + 6; while (*hx == ' ') hx++;
                unsigned char h[32]; int ok = 1;
                for (int i = 0; i < 32 && ok; i++) {
                    int hi = hexval(hx[i*2]), lo = (hx[i*2] ? hexval(hx[i*2+1]) : -1);
                    if (hi < 0 || lo < 0) ok = 0; else h[i] = (unsigned char)((hi << 4) | lo);
                }
                if (!ok) { print("cas: fetch needs a 64-hex-char key\n"); g_status = 1; }
                else {
                    unsigned long cap = 256 * 1024; char *out = malloc(cap);
                    long n = out ? sys_cas_fetch(h, out, cap - 1) : -1;
                    if (n < 0) { print("cas: not found / integrity check failed / too big\n"); g_status = 1; }
                    else { out[n] = 0; print(out); }
                    free(out);
                }
            } else {
                long n; char *b = slurp("/proc/cas", &n);
                if (b) { print(b); free(b); } else print("cas: store unavailable\n");
            }
        } else if (startswith(line, "crc32 ")) {
            const char *fp = line + 6; int any = 0;
            while (*fp) {
                while (*fp == ' ') fp++;
                if (!*fp) break;
                char fn[64]; int j = 0; while (*fp && *fp != ' ' && j < 63) fn[j++] = *fp++; fn[j] = 0; sh_unprot_buf(fn);
                any = 1;
                long cn; char *cbuf = slurp(fn, &cn);
                if (!cbuf) { print("crc32: no such file: "); print(fn); print("\n"); continue; }
                unsigned c = 0xFFFFFFFFu;
                for (long i = 0; i < cn; i++) {
                    c ^= (unsigned char)cbuf[i];
                    for (int k = 0; k < 8; k++) c = (c >> 1) ^ ((c & 1) ? 0xEDB88320u : 0u);
                }
                c ^= 0xFFFFFFFFu; free(cbuf);
                char hex[9]; const char *hd = "0123456789abcdef";
                for (int i = 0; i < 8; i++) hex[i] = hd[(c >> ((7 - i) * 4)) & 0xF];
                hex[8] = 0;
                print("  "); print(hex); print("  "); print(fn); print("\n");
            }
            if (!any) print("usage: crc32 <file>...\n");
        } else if (startswith(line, "grep ")) {
            char *p = line + 5; char pats[8][40]; int npat = 0, ci = 0, nn = 0, cc = 0, vv = 0, ll = 0, actx = 0, bctx = 0, oo = 0, wm = 0, qq = 0, xm = 0;
            while (*p == ' ') p++;
            while (p[0] == '-' && p[1] && p[1] != ' ') {
                if (p[1] == '-' && (p[2] == ' ' || p[2] == 0)) { p += 2; while (*p == ' ') p++; break; }
                if (p[1] == 'e' && (p[2] == ' ' || p[2] == 0)) {
                    p += 2; while (*p == ' ') p++;
                    int q = 0; while (*p && *p != ' ') { if (npat < 8 && q < 39) pats[npat][q++] = *p; p++; }
                    if (npat < 8) { pats[npat][q] = 0; sh_unprot_buf(pats[npat]); npat++; }
                    while (*p == ' ') p++;
                    continue;
                }
                if ((p[1] == 'A' || p[1] == 'B' || p[1] == 'C') && (p[2] == ' ' || (p[2] >= '0' && p[2] <= '9'))) {
                    char which = p[1]; p += 2; while (*p == ' ') p++;
                    int v = 0; while (*p >= '0' && *p <= '9') v = v * 10 + (*p++ - '0');
                    if (v > 16) v = 16;
                    if (which == 'A' || which == 'C') actx = v;
                    if (which == 'B' || which == 'C') bctx = v;
                    while (*p == ' ') p++;
                    continue;
                }
                int t, valid = 1;
                for (t = 1; p[t] && p[t] != ' '; t++) if (p[t] != 'i' && p[t] != 'n' && p[t] != 'c' && p[t] != 'v' && p[t] != 'l' && p[t] != 'o' && p[t] != 'w' && p[t] != 'q' && p[t] != 'x') valid = 0;
                if (!valid) break;
                for (t = 1; p[t] && p[t] != ' '; t++) { if (p[t] == 'i') ci = 1; else if (p[t] == 'n') nn = 1; else if (p[t] == 'c') cc = 1; else if (p[t] == 'v') vv = 1; else if (p[t] == 'l') ll = 1; else if (p[t] == 'w') wm = 1; else if (p[t] == 'q') qq = 1; else if (p[t] == 'x') xm = 1; else oo = 1; }
                p += t; while (*p == ' ') p++;
            }
            if (npat == 0) {
                int i = 0; while (*p && *p != ' ' && i < 39) pats[0][i++] = *p++;
                pats[0][i] = 0; sh_unprot_buf(pats[0]); if (i) npat = 1;
                while (*p == ' ') p++;
            }
            if (npat == 0 || *p == 0) { print("usage: grep [-incvlo] [-e pat] [-A/B/C N]... <pattern> <file>...  (regex: ^ $ . * [..] \\)\n"); g_status = 1; }
            else {
                const char *cq = p; int fcount = 0;
                while (*cq) { while (*cq == ' ') cq++; if (!*cq) break; fcount++; while (*cq && *cq != ' ') cq++; }
                int hits = 0;
                while (*p) {
                    while (*p == ' ') p++;
                    if (!*p) break;
                    char name[64]; int j = 0;
                    while (*p && *p != ' ' && j < 63) name[j++] = *p++;
                    name[j] = 0; sh_unprot_buf(name);
                    long n; char *buf = slurp(name, &n);
                    if (!buf) { perr("grep: no such file: "); print(name); print("\n"); continue; }
                    buf[n] = 0;
                    int ls = 0, lno = 0;
                    int after = 0, last_printed = 0;
                    int bls[16], bend[16], blno[16], bn = 0;
                    for (long k = 0; k <= n; k++) {
                        if (k == n || buf[k] == '\n') {
                            lno++;
                            char save = buf[k]; buf[k] = 0;
                            int found = 0;
                            for (int pi = 0; pi < npat; pi++) if ((xm ? gr_match_line : wm ? gr_match_word : gr_match)(pats[pi], buf + ls, ci)) { found = 1; break; }
                            int hit = vv ? !found : found;
                            if (qq) { buf[k] = save; if (hit) { hits = 1; break; } ls = (int)k + 1; continue; }
                            if (oo) {
                                if (found) {
                                    hits++;
                                    if (!cc && !ll) {
                                        const char *lp = buf + ls;
                                        for (;;) {
                                            const char *bms = 0, *bme = 0; int got = 0;
                                            for (int pi = 0; pi < npat; pi++) {
                                                const char *ms, *me;
                                                if (gr_match_span(pats[pi], lp, ci, &ms, &me))
                                                    if (!got || ms < bms || (ms == bms && me > bme)) { got = 1; bms = ms; bme = me; }
                                            }
                                            if (!got) break;
                                            if (bme > bms) { char es = *bme; *(char *)bme = 0; grep_emit(name, fcount, nn, lno, bms, ':'); *(char *)bme = es; lp = bme; }
                                            else { if (!*lp) break; lp++; }
                                        }
                                    }
                                }
                            } else if (hit) {
                                hits++;
                                if (ll) { print(streq(name, "PIPE.TMP") ? "(standard input)" : name); print("\n"); buf[k] = save; break; }
                                if (!cc) {
                                    for (int z = 0; z < bn; z++) if (blno[z] > last_printed) {
                                        char bs = buf[bend[z]]; buf[bend[z]] = 0;
                                        grep_emit(name, fcount, nn, blno[z], buf + bls[z], '-');
                                        buf[bend[z]] = bs; last_printed = blno[z];
                                    }
                                    grep_emit(name, fcount, nn, lno, buf + ls, ':');
                                    last_printed = lno; after = actx;
                                }
                            } else if (after > 0 && !cc) {
                                grep_emit(name, fcount, nn, lno, buf + ls, '-');
                                last_printed = lno; after--;
                            }
                            if (bctx > 0) {
                                if (bn < bctx) { bls[bn] = ls; bend[bn] = (int)k; blno[bn] = lno; bn++; }
                                else { for (int z = 1; z < bctx; z++) { bls[z-1] = bls[z]; bend[z-1] = bend[z]; blno[z-1] = blno[z]; } bls[bctx-1] = ls; bend[bctx-1] = (int)k; blno[bctx-1] = lno; }
                            }
                            buf[k] = save;
                            ls = (int)k + 1;
                        }
                    }
                    free(buf);
                    if (qq && hits) break;
                }
                if (qq) { }
                else if (ll) { }
                else if (cc) { char cb[12]; itoa_simple(hits, cb); print("  "); print(cb); print("\n"); }
                else if (!hits && !cap_active()) print("  (no matches)\n");
                g_status = hits ? 0 : 1;
            }
        } else if (startswith(line, "wc ")) {
            const char *p = line + 3; char num[12];
            int tl = 0, tw = 0, nfiles = 0, tL = 0; long tb = 0;
            int wl = 0, ww = 0, wcb = 0, wL = 0;
            while (*p == ' ') p++;
            while (p[0] == '-' && p[1] && p[1] != ' ') {
                int t, valid = 1;
                for (t = 1; p[t] && p[t] != ' '; t++) if (p[t] != 'l' && p[t] != 'w' && p[t] != 'c' && p[t] != 'L') valid = 0;
                if (!valid) break;
                for (t = 1; p[t] && p[t] != ' '; t++) { if (p[t] == 'l') wl = 1; else if (p[t] == 'w') ww = 1; else if (p[t] == 'c') wcb = 1; else wL = 1; }
                p += t; while (*p == ' ') p++;
            }
            if (!wl && !ww && !wcb && !wL) { wl = ww = wcb = 1; }
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[64]; int j = 0;
                while (*p && *p != ' ' && j < 63) name[j++] = *p++;
                name[j] = 0; sh_unprot_buf(name);
                long n; char *buf = slurp(name, &n);
                if (!buf) { perr("wc: no such file: "); print(name); print("\n"); continue; }
                int lines = 0, words = 0, inword = 0, longest = 0, cur = 0;
                for (long i = 0; i < n; i++) {
                    char c = buf[i];
                    if (c == '\n') { lines++; if (cur > longest) longest = cur; cur = 0; }
                    else cur++;
                    if (c == ' ' || c == '\t' || c == '\n' || c == '\r') inword = 0;
                    else if (!inword) { inword = 1; words++; }
                }
                if (cur > longest) longest = cur;
                if (wl) { print("  lines "); itoa_simple(lines, num); print(num); }
                if (ww) { print("  words "); itoa_simple(words, num); print(num); }
                if (wcb) { print("  bytes "); itoa_simple((int)n, num); print(num); }
                if (wL) { print("  longest "); itoa_simple(longest, num); print(num); }
                if (!streq(name, "PIPE.TMP")) { print("  "); print(name); }
                print("\n");
                tl += lines; tw += words; tb += n; nfiles++; if (longest > tL) tL = longest;
                free(buf);
            }
            if (nfiles > 1) {
                if (wl) { print("  lines "); itoa_simple(tl, num); print(num); }
                if (ww) { print("  words "); itoa_simple(tw, num); print(num); }
                if (wcb) { print("  bytes "); itoa_simple((int)tb, num); print(num); }
                if (wL) { print("  longest "); itoa_simple(tL, num); print(num); }
                print("  total\n");
            }
            if (nfiles == 0) print("usage: wc [-lwc] <file>...\n");
        } else if (startswith(line, "hexdump ")) {
            const char *fp = line + 8; int any = 0, fc = 0;
            { const char *cq = fp; while (*cq) { while (*cq==' ') cq++; if (!*cq) break; fc++; while (*cq && *cq!=' ') cq++; } }
            while (*fp) {
                while (*fp == ' ') fp++;
                if (!*fp) break;
                char name[64]; int j = 0; while (*fp && *fp != ' ' && j < 63) name[j++] = *fp++; name[j] = 0; sh_unprot_buf(name);
                any = 1;
                long n; char *buf = slurp(name, &n);
                if (!buf) { perr("hexdump: no such file: "); print(name); print("\n"); continue; }
                if (fc > 1) { print("==> "); print(name); print(" <==\n"); }
                const char *H = "0123456789abcdef";
                for (long off = 0; off < n; off += 8) {
                    char h[56]; int p = 0;
                    for (int s = 28; s >= 0; s -= 4) h[p++] = H[(off >> s) & 0xF];
                    h[p++] = ' '; h[p++] = ' ';
                    for (int i = 0; i < 8; i++) {
                        if (off + i < n) { unsigned char c = (unsigned char)buf[off+i];
                            h[p++] = H[c >> 4]; h[p++] = H[c & 0xF]; }
                        else { h[p++] = ' '; h[p++] = ' '; }
                        h[p++] = ' ';
                    }
                    h[p++] = ' ';
                    for (int i = 0; i < 8 && off + i < n; i++) {
                        unsigned char c = (unsigned char)buf[off+i];
                        h[p++] = (c >= 32 && c < 127) ? (char)c : '.';
                    }
                    h[p++] = '\n'; h[p] = 0;
                    { char sv = h[8];  h[8]  = 0; sys_setcolor(8); print(h);      h[8]  = sv; }
                    { char sv = h[35]; h[35] = 0; sys_setcolor(0); print(h + 8);  h[35] = sv; }
                    sys_setcolor(4); print(h + 35); sys_setcolor(0);
                }
                free(buf);
            }
            if (!any) print("usage: hexdump <file>...\n");
        } else if (startswith(line, "find ")) {
            static char fb[2048];
            sh_unprot_buf(line + 5);
            long n = sys_find(line + 5, fb, sizeof(fb));
            if (n > 0) { fb[n] = 0; print_tree_colored(fb); } else if (!cap_active()) print("(no matches)\n");
        } else if (streq(line, "tree")) {
            static char tb[2048];
            long n = sys_tree(tb, sizeof(tb));
            if (n <= 0) print("(empty)\n"); else { tb[n] = 0; print_tree_colored(tb); }
        } else if (startswith(line, "mkdir ")) {
            const char *p = line + 6; int any = 0, parents = 0;
            while (*p == ' ') p++;
            if (p[0] == '-' && p[1] == 'p' && (p[2] == ' ' || p[2] == 0)) { parents = 1; p += 2; while (*p == ' ') p++; }
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[128]; int j = 0;
                while (*p && *p != ' ' && j < 127) name[j++] = *p++;
                name[j] = 0; sh_unprot_buf(name); any = 1;
                if (parents) {
                    char partial[128]; int pi = 0;
                    for (int k = 0; k <= j; k++) {
                        if (name[k] == '/' || name[k] == 0) {
                            if (pi > 0) { partial[pi] = 0; sys_mkdir(partial); }
                            if (name[k] == '/' && pi < 127) partial[pi++] = '/';
                        } else if (pi < 127) partial[pi++] = name[k];
                    }
                } else if (sys_mkdir(name) < 0) { perr("mkdir: failed (exists?): "); print(name); print("\n"); g_status = 1; }
                else { print("created "); print(name); print("/\n"); }
            }
            if (!any) print("usage: mkdir [-p] <dir>...\n");
        } else if (startswith(line, "ln -s ") || startswith(line, "ln ")) {
            const char *p = line + 3;
            while (*p == ' ') p++;
            int is_sym = 0;
            if (p[0] == '-' && p[1] == 's') { is_sym = 1; p += 2; while (*p == ' ') p++; }
            char target[96]; int j = 0;
            while (*p && *p != ' ' && j < 95) target[j++] = *p++;
            target[j] = 0; sh_unprot_buf(target);
            while (*p == ' ') p++;
            char link[96]; j = 0;
            while (*p && *p != ' ' && j < 95) link[j++] = *p++;
            link[j] = 0; sh_unprot_buf(link);
            if (!target[0] || !link[0]) print("usage: ln [-s] <a> <b>   (-s: symlink b->a under /tmp or ext2; else a hard link, same ext2 /diskN mount)\n");
            else if (is_sym) { if (sys_symlink(link, target) < 0) { perr("ln: symlink failed (linkpath under /tmp or an ext2 /diskN mount)\n"); g_status = 1; } }
            else if (sys_link(target, link) < 0) { perr("ln: hard link failed (both paths must be on the same ext2 /diskN mount)\n"); g_status = 1; }
            else { print(link); print(" -> "); print(target); print("\n"); }
        } else if (startswith(line, "stat ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            char fn[96]; int j = 0; while (*p && *p != ' ' && j < 95) fn[j++] = *p++; fn[j] = 0; sh_unprot_buf(fn);
            struct statx st;
            if (!fn[0] || sys_statx(fn, &st) != 0) { perr("stat: no such file: "); print(fn); print("\n"); g_status = 1; }
            else {
                unsigned t = st.stx_mode & S_IFMT;
                sys_setcolor(4); print("  File: "); sys_setcolor(0); print(fn); print("\n");
                sys_setcolor(4); print("  Type: "); sys_setcolor(0); print(t == S_IFDIR ? "directory" : (t == S_IFLNK ? "symlink" : "regular file")); print("\n");
                sys_setcolor(4); print("  Size: "); sys_setcolor(0); printl((long)st.stx_size); sys_setcolor(4); print("   Blocks: "); sys_setcolor(0); printl((long)st.stx_blocks);
                sys_setcolor(4); print("   Links: "); sys_setcolor(0); printl((long)st.stx_nlink); print("\n");
                unsigned m = st.stx_mode & 0777;
                sys_setcolor(4); print("  Mode: 0"); sys_setcolor(0); printl((m >> 6) & 7); printl((m >> 3) & 7); printl(m & 7);
                sys_setcolor(4); print("   Mtime(epoch): "); sys_setcolor(0); printl((long)st.stx_mtime); print("\n");
            }
        } else if (startswith(line, "fiemap ")) {
            const char *p = line + 7; while (*p == ' ') p++;
            char fn[96]; int j = 0; while (*p && *p != ' ' && j < 95) fn[j++] = *p++; fn[j] = 0; sh_unprot_buf(fn);
            struct fiemap_extent ext[16];
            int n = fn[0] ? (int)sys_fiemap(fn, ext, 16) : -1;
            if (n < 0) { print("fiemap: not an ext2-mount file (try /disk2/FILE), or absent\n"); g_status = 1; }
            else {
                print(fn); print(": "); printl(n); print(n == 1 ? " extent\n" : " extents\n");
                for (int i = 0; i < n; i++) {
                    print("  logical "); printl((long)ext[i].fe_logical);
                    print("  physical "); printl((long)ext[i].fe_physical);
                    print("  length "); printl((long)ext[i].fe_length);
                    if (ext[i].fe_flags & FIEMAP_EXTENT_LAST) print("  [last]");
                    print("\n");
                }
            }
        } else if (startswith(line, "fallocate ")) {
            const char *p = line + 10; while (*p == ' ') p++;
            if (startswith(p, "punch ")) {
                p += 6; while (*p == ' ') p++;
                char fn[96]; int j = 0; while (*p && *p != ' ' && j < 95) fn[j++] = *p++; fn[j] = 0; sh_unprot_buf(fn);
                while (*p == ' ') p++;
                unsigned long off = 0; while (*p >= '0' && *p <= '9') off = off * 10 + (unsigned long)(*p++ - '0');
                while (*p == ' ') p++;
                unsigned long len = 0; while (*p >= '0' && *p <= '9') len = len * 10 + (unsigned long)(*p++ - '0');
                if (!fn[0] || len == 0) print("usage: fallocate punch <path> <offset> <len>\n");
                else {
                    long r = sys_fallocate(fn, FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE, off, len);
                    if (r < 0) { perr("fallocate: failed (ext2 /diskN file only)\n"); g_status = 1; }
                    else { print("punched "); printl(r); print(r == 1 ? " block (hole)\n" : " blocks (hole)\n"); }
                }
            } else print("usage: fallocate punch <path> <offset> <len>\n");
        } else if (startswith(line, "jail ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            char prog[32]; int j = 0;
            while (*p && *p != ' ' && j < 31) prog[j++] = *p++;
            prog[j] = 0; sh_unprot_buf(prog);
            while (*p == ' ') p++;
            char proms[64]; int k = 0;
            while (*p && k < 63) proms[k++] = *p++;
            proms[k] = 0; sh_unprot_buf(proms);
            if (!prog[0] || !proms[0]) print("usage: jail <prog> <promise>...   (e.g. jail clock stdio rpath)\n");
            else if (sys_jail(prog, proms, "") < 0) { print("jail: failed (bad promise or no such prog)\n"); g_status = 1; }
            else { print("jailed "); print(prog); print(" -> pledge("); print(proms); print(")\n"); }
        } else if (startswith(line, "bind ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            char from[64]; int j = 0; while (*p && *p != ' ' && j < 63) from[j++] = *p++;
            from[j] = 0; sh_unprot_buf(from);
            while (*p == ' ') p++;
            char to[64]; j = 0; while (*p && *p != ' ' && j < 63) to[j++] = *p++;
            to[j] = 0; sh_unprot_buf(to);
            if (!from[0] || !to[0]) print("usage: bind <from> <to>   (both absolute; e.g. bind /tmp /scratch)\n");
            else if (sys_bind(from, to) < 0) { print("bind: failed (absolute paths only, table full?)\n"); g_status = 1; }
            else { print("bound "); print(to); print(" -> "); print(from); print("\n"); }
        } else if (streq(line, "cd -")) {
            if (!prevcwd[0]) { print("cd: no previous directory\n"); g_status = 1; }
            else {
                char tmp[128]; scpy(tmp, cwd);
                if (sys_chdir(prevcwd) < 0) { print("cd: previous directory gone\n"); g_status = 1; }
                else { scpy(cwd, prevcwd); scpy(prevcwd, tmp); print(cwd); print("\n"); }
            }
        } else if (streq(line, "cd") || streq(line, "cd ~")) {
            scpy(prevcwd, cwd);
            sys_chdir("/"); cwd[0] = '/'; cwd[1] = 0;
        } else if (startswith(line, "cd ")) {
            char *path = line + 3; while (*path == ' ') path++;
            { int pl = (int)ustrlen(path); while (pl > 0 && path[pl-1] == ' ') path[--pl] = 0; }
            sh_unprot_buf(path);
            if (sys_chdir(path) < 0) { print("cd: no such directory\n"); g_status = 1; }
            else {
                scpy(prevcwd, cwd);
                char np[128]; normpath(cwd, path, np); scpy(cwd, np);
            }
        } else if (streq(line, "ps")) {
            char buf[512];
            long n = sys_ps(buf, sizeof(buf));
            if (n > 0) { buf[n] = 0; print("  PID STATE  NAME\n"); print_ps_colored(buf); }
            else print("ps: none\n");
        } else if (streq(line, "history")) {
            char buf[640];
            long n = sys_history(buf, sizeof(buf));
            if (n > 0) {
                buf[n] = 0;
                for (int i = 0; buf[i]; ) {
                    int eol = i; while (buf[eol] && buf[eol] != '\n') eol++;
                    int ns = i; while (ns < eol && buf[ns] == ' ') ns++;
                    while (ns < eol && buf[ns] >= '0' && buf[ns] <= '9') ns++;
                    while (ns < eol && buf[ns] == ' ') ns++;
                    char seg[200]; int s = 0;
                    for (int k = i; k < ns && s < 199; k++) seg[s++] = buf[k]; seg[s] = 0; sys_setcolor(8); print(seg); sys_setcolor(0);
                    s = 0; for (int k = ns; k < eol && s < 199; k++) seg[s++] = buf[k]; seg[s] = 0; print(seg);
                    if (buf[eol] == '\n') { print("\n"); eol++; }
                    i = eol;
                }
            } else print("  (no history yet)\n");
        } else if (streq(line, "df")) {
            char b[96]; long n = sys_df(b, sizeof(b));
            if (n > 0) {
                b[n] = 0;
                int i = 0; while (b[i] && !(b[i] >= '0' && b[i] <= '9')) i++;
                char hd[24]; int s = 0; for (int k = 0; k < i && s < 23; k++) hd[s++] = b[k]; hd[s] = 0; print(hd);
                int j = i; while (b[j] >= '0' && b[j] <= '9') j++;
                char fr[16]; s = 0; for (int k = i; k < j && s < 15; k++) fr[s++] = b[k]; fr[s] = 0;
                sys_setcolor(9); print(fr); sys_setcolor(0);
                print(b + j);
                long freev = 0; for (int k = i; k < j; k++) freev = freev * 10 + (b[k] - '0');
                long totv = 0; { int k = j; while (b[k] && !(b[k] >= '0' && b[k] <= '9')) k++;
                                 while (b[k] >= '0' && b[k] <= '9') totv = totv * 10 + (b[k++] - '0'); }
                print_usage_bar(totv > freev ? totv - freev : 0, totv);
            } else print("df: no disk\n");
        } else if (streq(line, "lspci")) {
            char buf[4096];
            long n = sys_lspci(buf, sizeof(buf));
            if (n > 0) { buf[n] = 0; print_lspci_colored(buf); } else print("lspci: no devices\n");
        } else if (streq(line, "lsblk")) {
            char buf[8192];
            long n = sys_lsblk(buf, sizeof(buf));
            if (n > 0) { buf[n] = 0; print_indented_ls(buf); } else print("lsblk: no block devices\n");
        } else if (streq(line, "mount")) {
            char buf[2048];
            long n = sys_mounts(buf, sizeof(buf));
            if (n > 0) { buf[n] = 0; print_firsttok_cyan(buf); print("  (cd into one to browse, e.g. cd /disk2)\n"); }
            else print("mount: no disk volumes\n");
        } else if (startswith(line, "losetup ")) {
            const char *f = line + 8; while (*f == ' ') f++;
            char fn[96]; int j = 0; while (*f && *f != ' ' && j < 95) fn[j++] = *f++; fn[j] = 0; sh_unprot_buf(fn);
            long idx = sys_losetup(fn);
            if (idx < 0) { print("losetup: not a FAT/ext2 image (or unreadable / too big)\n"); g_status = 1; }
            else { print("losetup: mounted "); print(fn); print(" as /disk"); printl(idx + 1); print("  (cd /disk"); printl(idx + 1); print(" to browse)\n"); }
        } else if (streq(line, "dmesg")) {
            long n; char *b = slurp("/proc/kmsg", &n);
            if (b) { print_dmesg_colored(b); if (n > 0 && b[n - 1] != '\n') print("\n"); free(b); }
            else print("dmesg: kernel log unavailable\n");
        } else if (streq(line, "measure")) {
            long n; char *b = slurp("/proc/measure", &n);
            if (b) { print(b); free(b); }
            else print("measure: unavailable\n");
        } else if (streq(line, "top")) {
            int quit = 0;
            while (!quit) {
                sys_clear();
                long n; char *b = slurp("/proc/sched", &n);
                if (b) { print(b); free(b); } else { print("top: /proc/sched unavailable\n"); break; }
                print("\n(press any key to exit)\n");
                for (int t = 0; t < 10; t++) {
                    if (sys_pollkey() != -1) { quit = 1; break; }
                    sys_sleep(100);
                }
            }
        } else if (streq(line, "smaps")) {
            unsigned long len = 64 * 4096;
            unsigned char *m = (unsigned char *)sys_mmap(len);
            if (m) for (unsigned long i = 0; i < len; i += 4096) m[i] = 1;
            long n; char *bb = slurp("/proc/self/smaps", &n);
            if (bb && n > 0) { bb[n] = 0; print(bb); free(bb); } else { print("smaps: read failed\n"); g_status = 1; }
            if (m) sys_munmap(m, len);
        } else if (streq(line, "rawkey")) {
            struct termios old, raw;
            if (sys_tcgetattr(&old) != 0) { print("rawkey: tcgetattr failed\n"); g_status = 1; }
            else {
                raw = old; raw.c_lflag &= ~(unsigned)ICANON;
                sys_tcsetattr(&raw);
                print("raw mode on: press one key (NO Enter)... ");
                char ch = 0; long r = sys_read(0, &ch, 1);
                sys_tcsetattr(&old);
                print("\n");
                if (r == 1) {
                    const char *H = "0123456789abcdef"; char hx[3] = { H[(ch >> 4) & 15], H[ch & 15], 0 };
                    char pr[2] = { (ch >= 32 && ch < 127) ? ch : '?', 0 };
                    print("read 1 byte unbuffered: '"); print(pr); print("' (0x"); print(hx); print(")\n");
                    print("TTY raw line discipline OK (cooked mode restored)\n");
                } else { print("rawkey: read returned "); printl(r); print("\n"); g_status = 1; }
            }
        } else if (startswith(line, "xattr ")) {
            char *p = line + 6; while (*p == ' ') p++;
            char sub[8]; int si = 0; while (*p && *p != ' ' && si < 7) sub[si++] = *p++; sub[si] = 0;
            while (*p == ' ') p++;
            char path[128]; int pi = 0; while (*p && *p != ' ' && pi < 127) path[pi++] = *p++; path[pi] = 0;
            while (*p == ' ') p++;
            if (streq(sub, "list") && path[0]) {
                char names[512]; long n = sys_listxattr(path, names, sizeof names);
                if (n < 0) { print("xattr: not an ext2 file (or no EA region)\n"); g_status = 1; }
                else if (n == 0) print("(no attributes)\n");
                else { if (n > (long)sizeof names) n = sizeof names; names[sizeof names - 1] = 0;
                       long i = 0; while (i < n && names[i]) { print(names + i); print("\n");
                                                               while (i < n && names[i]) i++; i++; } }
            } else if (streq(sub, "get") && path[0]) {
                char name[80]; int ni = 0; while (*p && *p != ' ' && ni < 79) name[ni++] = *p++; name[ni] = 0;
                char val[256]; long n = sys_getxattr(path, name, val, sizeof val - 1);
                if (n < 0) { print("xattr: not found\n"); g_status = 1; }
                else { if (n > (long)sizeof val - 1) n = sizeof val - 1; val[n] = 0; print(val); print("\n"); }
            } else if (streq(sub, "set") && path[0]) {
                char name[80]; int ni = 0; while (*p && *p != ' ' && ni < 79) name[ni++] = *p++; name[ni] = 0;
                while (*p == ' ') p++;
                unsigned long vl = 0; while (p[vl]) vl++;
                long n = sys_setxattr(path, name, p, vl);
                if (n < 0) { print("xattr: set failed (needs an ext2 256-byte-inode file; name=user.* ; small value)\n"); g_status = 1; }
                else print("xattr set\n");
            } else if ((streq(sub, "rm") || streq(sub, "remove")) && path[0]) {
                char name[80]; int ni = 0; while (*p && *p != ' ' && ni < 79) name[ni++] = *p++; name[ni] = 0;
                if (sys_removexattr(path, name) < 0) { print("xattr: remove failed (not found?)\n"); g_status = 1; }
                else print("xattr removed\n");
            } else print("usage: xattr get|set|rm|list PATH [user.NAME [VALUE]]\n");
        } else if (startswith(line, "ext2caps")) {
            const char *M = "/disk2";
            { const char *q = line + 8; while (*q == ' ') q++; if (*q) M = q; }
            int ok = 1;
            char p[192], p2[192];
            int ml = 0; while (M[ml] && ml < 64) ml++;

            { int n = 0; for (int i = 0; i < ml; i++) p[n++] = M[i];
              for (const char *t = "/Case.txt"; *t; t++) p[n++] = *t; p[n] = 0; }
            { int n = 0; for (int i = 0; i < ml; i++) p2[n++] = M[i];
              for (const char *t = "/case.txt"; *t; t++) p2[n++] = *t; p2[n] = 0; }
            sys_delete(p); sys_delete(p2);
            if (sys_writefile(p, "UPPER", 5) < 0 || sys_writefile(p2, "lower", 5) < 0) {
                print("ext2caps: case-pair create failed\n"); ok = 0;
            } else {
                char a[8], b[8];
                long ra = sys_readfile(p, a, sizeof a), rb2 = sys_readfile(p2, b, sizeof b);
                if (ra != 5 || rb2 != 5 || a[0] != 'U' || b[0] != 'l') {
                    print("ext2caps: Foo.txt and foo.txt are NOT distinct files (case folded)\n"); ok = 0;
                }
            }

            if (ok) {
                int n = 0; for (int i = 0; i < ml; i++) p[n++] = M[i];
                for (int d = 0; d < 7 && ok; d++) {
                    p[n++] = '/';
                    for (int k = 0; k < 19; k++) p[n++] = (char)('a' + ((d * 7 + k) % 26));
                    p[n] = 0;
                    if (sys_mkdir(p) < 0) {
                        char db[24]; itoa_simple(d, db);
                        print("ext2caps: mkdir failed at depth "); print(db); print("\n"); ok = 0;
                    }
                }
                if (ok) {
                    for (const char *t = "/leaf.txt"; *t; t++) p[n++] = *t; p[n] = 0;
                    if (sys_writefile(p, "deep", 4) < 0) { print("ext2caps: deep-path write failed\n"); ok = 0; }
                    else { char g[8]; if (sys_readfile(p, g, sizeof g) != 4 || g[0] != 'd') {
                             print("ext2caps: deep-path read-back wrong\n"); ok = 0; } }
                }
            }

            if (ok) {
                int n = 0; for (int i = 0; i < ml; i++) p2[n++] = M[i];
                for (const char *t = "/link-to-case"; *t; t++) p2[n++] = *t; p2[n] = 0;
                { int m = 0; for (int i = 0; i < ml; i++) p[m++] = M[i];
                  for (const char *t = "/Case.txt"; *t; t++) p[m++] = *t; p[m] = 0; }
                sys_delete(p2);
                if (sys_symlink(p2, p) < 0) { print("ext2caps: symlink create failed\n"); ok = 0; }
                else {
                    char tgt[192]; long tn = sys_readlink(p2, tgt, sizeof tgt - 1);
                    if (tn <= 0) { print("ext2caps: readlink failed\n"); ok = 0; }
                    else { tgt[tn] = 0; if (!streq(tgt, p)) { print("ext2caps: symlink target wrong: "); print(tgt); print("\n"); ok = 0; } }
                }
            }

            if (ok) {
                int n = 0; for (int i = 0; i < ml; i++) p[n++] = M[i];
                for (const char *t = "/hl-a.txt"; *t; t++) p[n++] = *t; p[n] = 0;
                int m = 0; for (int i = 0; i < ml; i++) p2[m++] = M[i];
                for (const char *t = "/hl-b.txt"; *t; t++) p2[m++] = *t; p2[m] = 0;
                sys_delete(p); sys_delete(p2);
                if (sys_writefile(p, "shared-inode", 12) < 0) { print("ext2caps: hardlink setup failed\n"); ok = 0; }
                else if (sys_link(p, p2) < 0) { print("ext2caps: hard link failed\n"); ok = 0; }
                else {
                    sys_delete(p);
                    char g[16]; long r = sys_readfile(p2, g, sizeof g);
                    if (r != 12 || g[0] != 's') { print("ext2caps: hard link did not survive unlinking the original\n"); ok = 0; }
                }
            }

            int made = 0;
            if (ok) {
                int base = 0; for (int i = 0; i < ml; i++) p[base++] = M[i];
                for (const char *t = "/many"; *t; t++) p[base++] = *t; p[base] = 0;
                sys_mkdir(p);
                for (int i = 0; i < 400; i++) {
                    int n = base; p[n++] = '/';
                    char nb[12]; itoa_simple(i, nb);
                    for (const char *t = "entry-"; *t; t++) p[n++] = *t;
                    for (const char *t = nb; *t; t++) p[n++] = *t;
                    for (const char *t = ".txt"; *t; t++) p[n++] = *t;
                    p[n] = 0;
                    if (sys_writefile(p, "e", 1) < 0) break;
                    made++;
                }
                if (made < 400) { char mb[16]; itoa_simple(made, mb);
                    print("ext2caps: only "); print(mb); print(" of 400 files in one directory\n"); ok = 0; }
            }

            if (ok) { char mb[16]; itoa_simple(made, mb);
                print("ext2caps: case-sensitive pair, 7-deep ~160-char path, symlink, hard link surviving unlink, ");
                print(mb); print(" files in one directory -- OK\n"); }
            else print("ext2caps: VERIFY FAILED\n");
        } else if (streq(line, "syscount") || streq(line, "syscount on")) {
            struct bpf_insn prog[] = {
                { BPF_LDCTX,  0, 0, 0, 0 },
                { BPF_MAPINC, 0, 0, 0, 0 },
                { BPF_LDI,    1, 0, 0, 1 },
                { BPF_RET,    1, 0, 0, 0 },
            };
            if (sys_bpf_trace(prog, sizeof prog) == 0)
                print("syscount: counting syscalls system-wide -- `cat /proc/syscalls` for the histogram, `syscount off` to stop\n");
            else { print("syscount: failed to load the probe\n"); g_status = 1; }
        } else if (streq(line, "syscount off")) {
            sys_bpf_trace(0, 0);
            print("syscount: stopped (histogram cleared)\n");
        } else if (streq(line, "clockgt")) {
            struct timespec a, b, r;
            clock_gettime(CLOCK_MONOTONIC, &a);
            clock_gettime(CLOCK_REALTIME,  &r);
            print("clock_gettime via the vDSO page @ 0x80000000 (read straight from RAM, no syscall):\n");
            long ms = a.tv_nsec / 1000000;
            print("  MONOTONIC: "); printl(a.tv_sec); print(".");
            if (ms < 100) print("0"); if (ms < 10) print("0"); printl(ms);
            print(" s since boot\n");
            print("  REALTIME : "); printl(r.tv_sec); print(" Unix s (UTC) -- compare 'date'\n");
            long start = sys_uptime_ms();
            while (sys_uptime_ms() - start < 300) { }
            clock_gettime(CLOCK_MONOTONIC, &b);
            long dms = (b.tv_sec - a.tv_sec) * 1000 + (b.tv_nsec - a.tv_nsec) / 1000000;
            print("  re-read MONOTONIC after ~300ms: advanced "); printl(dms); print(" ms\n");
            if (dms < 150 || dms > 600 || r.tv_sec < 1700000000L) g_status = 1;
        } else if (streq(line, "wss") || startswith(line, "wss ")) {
            const char *who = "self"; int self = 1;
            if (startswith(line, "wss ")) { const char *a = line + 4; while (*a == ' ') a++; if (*a) { who = a; self = 0; } }
            char path[48]; int p = 0;
            const char *pre = "/proc/"; for (int i = 0; pre[i]; i++) path[p++] = pre[i];
            for (int i = 0; who[i] && who[i] != ' ' && p < 42; i++) path[p++] = who[i];
            const char *suf = "/wss"; for (int i = 0; suf[i]; i++) path[p++] = suf[i];
            path[p] = 0;
            long n; char *buf = slurp(path, &n);
            if (!buf) { print("wss: no such pid (try 'ps')\n"); g_status = 1; }
            else {
                print(buf); free(buf);
                if (self) {
                    sys_writefile("/proc/self/ctl", "clearref", 8);
                    print("-- clearref: cleared Accessed bits; re-reading after minimal activity --\n");
                    long n2; char *b2 = slurp(path, &n2);
                    if (b2) { print(b2); free(b2); }
                }
            }
        } else if (streq(line, "scores")) {
            static const struct { const char *name, *file; } hs[] = {
                {"Snake","SNAKE.HI"},{"Tetris","TETRIS.HI"},{"Breakout","BREAKOUT.HI"},
                {"2048","2048.HI"},{"Minesweeper","MINES.HI"},{"Flappy","FLAPPY.HI"},
                {"Space Invaders","SPACEINV.HI"},{"Frogger","FROGGER.HI"},{"15-Puzzle","FIFTEEN.HI"},
                {"Maze","MAZE.HI"},{"Simon","SIMON.HI"},{"Blackjack","BJ.HI"},
                {"Typing","TYPING.HI"},{"Yahtzee","YAHTZEE.HI"},{"Video Poker","VPOKER.HI"},
                {"Pac-Man","PACMAN.HI"},
            };
            print("High scores (your bests):\n");
            int any = 0;
            for (int i = 0; i < (int)(sizeof(hs)/sizeof(hs[0])); i++) {
                long n; char *b = slurp(hs[i].file, &n);
                if (b && n > 0) {
                    int j = 0; while (j < n && b[j] >= '0' && b[j] <= '9') j++; b[j] = 0;
                    if (j > 0) { print("  "); print(hs[i].name); print(": "); print(b); print("\n"); any = 1; }
                }
                if (b) free(b);
            }
            if (!any) print("  (none yet - go set some!)\n");
        } else if (streq(line, "screenshot") || startswith(line, "screenshot ")) {
            char *fn = line + 10; while (*fn == ' ') fn++;
            sh_unprot_buf(fn);
            if (!*fn) fn = "SHOT.BMP";
            if (sys_screenshot(fn) < 0) print("screenshot: failed\n");
            else { print("saved screen to "); print(fn); print("\n"); }
        } else if (streq(line, "wallpaper") || startswith(line, "wallpaper ")) {
            char *fn = line + 9; while (*fn == ' ') fn++;
            sh_unprot_buf(fn);
            if (!*fn) print("usage: wallpaper <file>\n");
            else if (sys_setwall(fn) < 0) { print("wallpaper: cannot load "); print(fn); print("\n"); }
            else { print("wallpaper set to "); print(fn); print("\n"); }
        } else if (streq(line, "mem")) {
            char buf[128];
            sys_sysinfo(buf, sizeof(buf));
            print(buf);
        } else if (streq(line, "uptime")) {
            long n; char *u = slurp("/proc/uptime", &n);
            long secs = 0;
            if (u) { for (int i = 0; u[i] && u[i] != '.' && u[i] != ' '; i++) if (u[i] >= '0' && u[i] <= '9') secs = secs * 10 + (u[i] - '0'); free(u); }
            long d = secs / 86400, h = (secs % 86400) / 3600, m = (secs % 3600) / 60, s = secs % 60;
            print("up "); sys_setcolor(4);
            if (d) { printl(d); print("d "); }
            printl(h); print("h "); printl(m); print("m "); printl(s); print("s");
            sys_setcolor(0);
            char *la = slurp("/proc/loadavg", &n);
            if (la) {
                print(",  load average: "); sys_setcolor(3);
                int fld = 0;
                for (int i = 0; la[i] && fld < 3; i++) {
                    if (la[i] == ' ') { fld++; if (fld < 3) print(", "); }
                    else { char c[2] = { la[i], 0 }; print(c); }
                }
                sys_setcolor(0);
                free(la);
            }
            print("\n");
        } else if (streq(line, "uname") || startswith(line, "uname ")) {
            struct utsname u;
            if (sys_uname(&u) == 0) {
                if (streq(line, "uname")) { print(u.sysname); print("\n"); }
                else { print(u.sysname); print(" "); print(u.nodename); print(" "); print(u.release);
                       print(" "); print(u.version); print(" "); print(u.machine); print("\n"); }
            } else { print("uname: failed\n"); g_status = 1; }
        } else if (streq(line, "whoami")) {
            print("root\n");
        } else if (streq(line, "hostname")) {
            char h[64]; if (sys_gethostname(h, sizeof h) == 0) { print(h); print("\n"); }
        } else if (startswith(line, "hostname ")) {
            const char *p = line + 9; while (*p == ' ') p++;
            char nm[64]; int i = 0; while (*p && *p != ' ' && i < 63) nm[i++] = *p++; nm[i] = 0; sh_unprot_buf(nm);
            if (i > 0 && sys_sethostname(nm, (unsigned long)i) == 0) { print("hostname set to "); print(nm); print("\n"); }
            else { print("usage: hostname [NAME]\n"); g_status = 1; }
        } else if (streq(line, "free")) {
            long n; char *m = slurp("/proc/meminfo", &n);
            long v[3] = { 0, 0, 0 }; int vi = 0;
            if (m) {
                for (int i = 0; m[i] && vi < 3; ) {
                    if (m[i] == ':') { i++; while (m[i] == ' ') i++; long x = 0; while (m[i] >= '0' && m[i] <= '9') x = x * 10 + (m[i++] - '0'); v[vi++] = x; }
                    else i++;
                }
                free(m);
            }
            print("Mem:  total "); printl(v[0]); print(" kB,  used "); sys_setcolor(7); printl(v[2]); sys_setcolor(0); print(" kB,  free "); sys_setcolor(9); printl(v[1]); sys_setcolor(0); print(" kB\n");
            print_usage_bar(v[2], v[0]);
        } else if (streq(line, "neofetch") || streq(line, "screenfetch")) {
            struct utsname u; int have_u = (sys_uname(&u) == 0);
            char hn[64]; if (sys_gethostname(hn, sizeof hn) != 0 || !hn[0]) scpy(hn, "osdev");
            long n, secs = 0;
            { char *up = slurp("/proc/uptime", &n);
              if (up) { for (int i = 0; up[i] && up[i] != '.' && up[i] != ' '; i++)
                            if (up[i] >= '0' && up[i] <= '9') secs = secs * 10 + (up[i] - '0');
                        free(up); } }
            long ud = secs / 86400, uh = (secs % 86400) / 3600, um = (secs % 3600) / 60;
            long mt = 0, mu = 0;
            { char *m = slurp("/proc/meminfo", &n); long v[3] = { 0, 0, 0 }; int vi = 0;
              if (m) { for (int i = 0; m[i] && vi < 3; ) {
                           if (m[i] == ':') { i++; while (m[i] == ' ') i++; long x = 0;
                               while (m[i] >= '0' && m[i] <= '9') x = x * 10 + (m[i++] - '0'); v[vi++] = x; }
                           else i++; }
                       free(m); }
              mt = v[0] / 1024; mu = v[2] / 1024; }
            int cores = 0;
            { char *ci = slurp("/proc/cpuinfo", &n);
              if (ci) { for (int i = 0; ci[i]; i++) if (ci[i] == ':') { int j = i + 1; while (ci[j] == ' ' || ci[j] == '\t') j++;
                            while (ci[j] >= '0' && ci[j] <= '9') cores = cores * 10 + (ci[j++] - '0'); break; }
                        free(ci); } }
            long dfree = 0, dtot = 0;
            { char db[96]; long dn = sys_df(db, sizeof db);
              if (dn > 0) { db[dn] = 0; int i = 0;
                  while (db[i] && !(db[i] >= '0' && db[i] <= '9')) i++;
                  while (db[i] >= '0' && db[i] <= '9') dfree = dfree * 10 + (db[i++] - '0');
                  while (db[i] && !(db[i] >= '0' && db[i] <= '9')) i++;
                  while (db[i] >= '0' && db[i] <= '9') dtot = dtot * 10 + (db[i++] - '0'); } }
            long dused = dtot > dfree ? dtot - dfree : 0;
            sys_setcolor(6); print("    .--------------.\n");
            print("    |   "); sys_setcolor(4); print("OS-DEV"); sys_setcolor(6); print("     |\n");
            print("    |   "); sys_setcolor(4); print("x86_64"); sys_setcolor(6); print("     |\n");
            print("    '--------------'\n");
            print("       |______|\n"); sys_setcolor(0); print("\n");
            print("  "); sys_setcolor(3); print("root"); sys_setcolor(8); print("@");
            sys_setcolor(4); print(hn); sys_setcolor(0); print("\n");
            print("  "); sys_setcolor(4); print("OS:      "); sys_setcolor(0); print("OS-DEV x86_64\n");
            print("  "); sys_setcolor(4); print("Kernel:  "); sys_setcolor(0);
            if (have_u) { print(u.release); print(" "); print(u.version); } else print("1.0");
            print("\n");
            print("  "); sys_setcolor(4); print("CPU:     "); sys_setcolor(0); print("x86_64");
            if (cores > 0) { print(" ("); printl(cores); print(cores == 1 ? " core)" : " cores)"); } print("\n");
            print("  "); sys_setcolor(4); print("Uptime:  "); sys_setcolor(0);
            if (ud) { printl(ud); print("d "); } printl(uh); print("h "); printl(um); print("m\n");
            print("  "); sys_setcolor(4); print("Shell:   "); sys_setcolor(0); print("osdev-sh\n");
            print("  "); sys_setcolor(4); print("Memory:  "); sys_setcolor(0);
            sys_setcolor(7); printl(mu); sys_setcolor(0); print(" / "); printl(mt); print(" MB\n");
            print("  "); sys_setcolor(4); print("Disk:    "); sys_setcolor(0);
            sys_setcolor(7); printl(dused / 1024); sys_setcolor(0); print(" / "); printl(dtot / 1024); print(" MB\n");
            print("  "); sys_setcolor(4); print("Term:    "); sys_setcolor(0); print("44x17\n  ");
            for (int c = 1; c <= 9; c++) { sys_setcolor(c); print("###"); }
            sys_setcolor(0); print("\n");
        } else if (streq(line, "id")) {
            print("uid=0(root) gid=0(root)\n");
        } else if (streq(line, "clear")) {
            sys_clear();
        } else if (startswith(line, "linux ")) {
            const char *p = line + 6; while (*p == ' ') p++;
            char path[192]; int k = 0;
            while (*p && *p != ' ' && k < (int)sizeof path - 1) path[k++] = *p++;
            path[k] = 0;
            while (*p == ' ') p++;
            if (!path[0]) { print("usage: linux <path> [args...]\n"); g_status = 2; }
            else {
                long pid = sys_linux_run(path, p);
                if (pid < 0) { print("linux: could not start "); print(path); print("\n"); g_status = 1; }
                else { print("linux: started "); print(path); print(" as pid "); printl((int)pid); print("\n"); }
            }
        } else if (streq(line, "reboot")) {
            print("rebooting...\n");
            sys_reboot();
        } else if (streq(line, "poweroff") || streq(line, "shutdown") || streq(line, "halt")) {
            print("powering off...\n");
            sys_poweroff();
        } else if (startswith(line, "kill ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            int pid = 0; while (*p >= '0' && *p <= '9') pid = pid * 10 + (*p++ - '0');
            if (pid <= 0) { print("usage: kill <pid>   (run 'ps' for pids)\n"); g_status = 2; }
            else if (sys_kill(pid) == 0) { print("asked pid "); printl(pid); print(" to close\n"); }
            else { print("kill: no such process: "); printl(pid); print("\n"); g_status = 1; }
        } else if (streq(line, "cal")) {
            cmd_cal();
        } else if (startswith(line, "cal ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            if (p[0] == '-' && p[1] == 'y') {
                p += 2; while (*p == ' ') p++;
                int y = 0; while (*p >= '0' && *p <= '9') { if (y < 1000000) y = y*10 + (*p - '0'); p++; }
                if (y < 1 || y > 9999) print("usage: cal -y <year>\n");
                else for (int mm = 1; mm <= 12; mm++) cmd_cal_ym(y, mm, 0);
            } else if (p[0] == '-' && p[1] == '3') {
                char t[24]; sys_time(t, sizeof(t));
                int y = (t[0]-'0')*1000 + (t[1]-'0')*100 + (t[2]-'0')*10 + (t[3]-'0');
                int m = (t[5]-'0')*10 + (t[6]-'0'), today = (t[8]-'0')*10 + (t[9]-'0');
                int pm = m-1, py = y; if (pm < 1) { pm = 12; py--; }
                int nm = m+1, ny = y; if (nm > 12) { nm = 1; ny++; }
                cmd_cal_ym(py, pm, 0); cmd_cal_ym(y, m, today); cmd_cal_ym(ny, nm, 0);
            } else {
                int m = 0, y = 0;
                while (*p >= '0' && *p <= '9') { if (m < 1000000) m = m*10 + (*p - '0'); p++; }
                while (*p == ' ') p++;
                while (*p >= '0' && *p <= '9') { if (y < 1000000) y = y*10 + (*p - '0'); p++; }
                if (m < 1 || m > 12 || y < 1 || y > 9999) print("usage: cal <month 1-12> <year>  |  cal -y <year>  |  cal -3\n");
                else cmd_cal_ym(y, m, 0);
            }
        } else if (startswith(line, "weekday ")) {
            const char *p = line + 8; while (*p == ' ') p++;
            int dig[8], k = 0;
            while (*p >= '0' && *p <= '9' && k < 8) dig[k++] = *p++ - '0';
            if (k != 8) print("usage: weekday YYYYMMDD   (e.g. weekday 20000101)\n");
            else {
                int y = dig[0]*1000 + dig[1]*100 + dig[2]*10 + dig[3];
                int m = dig[4]*10 + dig[5], d = dig[6]*10 + dig[7];
                if (m < 1 || m > 12 || d < 1 || d > 31) print("weekday: bad date\n");
                else {
                    static const int tt[] = { 0,3,2,5,0,3,5,1,4,6,2,4 };
                    int yy = y - (m < 3);
                    int w = (yy + yy/4 - yy/100 + yy/400 + tt[m-1] + d) % 7;
                    static const char *names[] = { "Sunday","Monday","Tuesday","Wednesday","Thursday","Friday","Saturday" };
                    print("  "); print(names[w]); print("\n");
                }
            }
        } else if (startswith(line, "dur ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            long s = 0; int any = 0;
            while (*p >= '0' && *p <= '9') { if (s < 100000000000L) s = s * 10 + (*p - '0'); p++; any = 1; }
            if (!any) print("usage: dur <seconds>   (e.g. dur 90061)\n");
            else {
                long d = s/86400, h = (s%86400)/3600, m = (s%3600)/60, sec = s%60;
                print("  ");
                if (d) { printl(d); print("d "); }
                if (d || h) { printl(h); print("h "); }
                if (d || h || m) { printl(m); print("m "); }
                printl(sec); print("s\n");
            }
        } else if (streq(line, "date")) {
            char buf[24];
            sys_time(buf, sizeof(buf));
            int dl = 0; while (buf[dl] && buf[dl] != ' ') dl++;
            char dpart[16]; int i = 0; for (; i < dl && i < 15; i++) dpart[i] = buf[i]; dpart[i] = 0;
            sys_setcolor(4); print(dpart); sys_setcolor(3); print(buf + dl); sys_setcolor(0);
        } else if (startswith(line, "date +")) {
            const char *fmt = line + 6;
            char buf[24]; sys_time(buf, sizeof buf);
            char out[128]; int o = 0;
            for (const char *f = fmt; *f && o < 110; f++) {
                if (*f == '%' && f[1]) {
                    f++;
                    switch (*f) {
                        case 'Y': out[o++]=buf[0]; out[o++]=buf[1]; out[o++]=buf[2]; out[o++]=buf[3]; break;
                        case 'y': out[o++]=buf[2]; out[o++]=buf[3]; break;
                        case 'm': out[o++]=buf[5]; out[o++]=buf[6]; break;
                        case 'd': out[o++]=buf[8]; out[o++]=buf[9]; break;
                        case 'H': out[o++]=buf[11]; out[o++]=buf[12]; break;
                        case 'M': out[o++]=buf[14]; out[o++]=buf[15]; break;
                        case 'S': out[o++]=buf[17]; out[o++]=buf[18]; break;
                        case 'F': for (int k = 0; k < 10; k++) out[o++]=buf[k]; break;
                        case 'T': for (int k = 11; k < 19; k++) out[o++]=buf[k]; break;
                        case '%': out[o++]='%'; break;
                        default: out[o++]='%'; out[o++]=*f; break;
                    }
                } else out[o++]=*f;
            }
            out[o]=0; print(out); print("\n");
        } else if (streq(line, "sntp") || streq(line, "ntpdate")) {
            char before[24]; sys_time(before, sizeof before);
            print("sntp: querying pool.ntp.org (UDP 123)...\n");
            if (sys_sntp() < 0) { print("sntp: no reply (UDP 123 may be blocked)\n"); g_status = 1; }
            else {
                char after[24]; sys_time(after, sizeof after);
                print("  before: "); print(before);
                print("  after:  "); print(after);
                print("  clock synced (UTC) from pool.ntp.org\n");
            }
        } else if (streq(line, "ver")) {
            print("OS-DEV 0.1 (x86_64, built from scratch)\n");
        } else if (streq(line, "pid")) {
            char num[12];
            itoa_simple(sys_getpid(), num);
            print("pid = ");
            print(num);
            print("\n");
        } else if (streq(line, "echo")) {
            print("\n");
        } else if (startswith(line, "echo ")) {
            char *a = line + 5;
            sh_unprot_buf(a);
            if (streq(a, "-n")) { }
            else if (startswith(a, "-n ")) print(a + 3);
            else { print(a); print("\n"); }
        } else if (startswith(line, "printf ")) {
            const char *p = line + 7; while (*p == ' ') p++;
            char fmt[256]; int fi = 0; while (*p && *p != ' ' && fi < 255) fmt[fi++] = *p++; fmt[fi] = 0; sh_unprot_buf(fmt);
            while (*p == ' ') p++;
            static char abuf[512]; char *av[32]; int ac = 0, bi = 0;
            while (*p && ac < 32) {
                if (bi >= 511) break;
                av[ac++] = abuf + bi;
                while (*p && *p != ' ' && bi < 511) abuf[bi++] = *p++;
                if (bi < 512) abuf[bi++] = 0;
                while (*p == ' ') p++;
            }
            for (int i = 0; i < ac; i++) sh_unprot_buf(av[i]);
            int has_spec = 0;
            for (const char *f = fmt; *f; f++) if (*f == '%' && f[1] && f[1] != '%') has_spec = 1;
            int ai = 0;
            for (;;) {
                int start_ai = ai;
                for (const char *f = fmt; *f; f++) {
                    if (*f == '\\' && f[1]) {
                        f++;
                        char c;
                        if (*f == 'x' && f[1]) {
                            int v = 0, k = 0; f++;
                            while (k < 2 && ((*f>='0'&&*f<='9')||((*f|32)>='a'&&(*f|32)<='f'))) {
                                v = v*16 + ((*f<='9') ? *f-'0' : (*f|32)-'a'+10); f++; k++;
                            }
                            f--; c = (char)v;
                        } else if (*f >= '0' && *f <= '7') {
                            int v = 0, k = 0;
                            while (k < 3 && *f >= '0' && *f <= '7') { v = v*8 + (*f-'0'); f++; k++; }
                            f--; c = (char)v;
                        } else {
                            c = (*f=='n')?'\n':(*f=='t')?'\t':(*f=='r')?'\r':(*f=='e'||*f=='E')?27:
                                (*f=='a')?7:(*f=='b')?8:(*f=='f')?12:(*f=='v')?11:*f;
                        }
                        char s[2] = { c, 0 }; print(s);
                    } else if (*f == '%' && f[1]) {
                        f++;
                        if (*f == '%') { print("%"); }
                        else {
                            int left = 0, zero = 0, width = 0;
                            while (*f == '-' || *f == '0') { if (*f == '-') left = 1; else zero = 1; f++; }
                            while (*f >= '0' && *f <= '9' && width < 256) { width = width*10 + (*f - '0'); f++; }
                            char vs[80]; int vl = 0, consumed = 0, numeric = 0;
                            if (*f == 's') { const char *a = ai < ac ? av[ai] : ""; while (a[vl] && vl < 79) { vs[vl] = a[vl]; vl++; } vs[vl] = 0; consumed = 1; }
                            else if (*f == 'c') { vs[0] = (char)(ai < ac ? av[ai][0] : 0); vs[1] = 0; vl = (vs[0] != 0); consumed = 1; }
                            else if (*f == 'd' || *f == 'i') { itoa_simple(ai < ac ? (int)sh_str2long(av[ai]) : 0, vs); while (vs[vl]) vl++; consumed = 1; numeric = 1; }
                            else if (*f == 'x' || *f == 'X' || *f == 'o' || *f == 'u') {
                                unsigned long uv = ai < ac ? (unsigned long)(unsigned)(int)sh_str2long(av[ai]) : 0;
                                int base = (*f == 'o') ? 8 : (*f == 'u') ? 10 : 16;
                                utoa_base(uv, base, *f == 'X', vs); while (vs[vl]) vl++; consumed = 1; numeric = 1;
                            }
                            else { vs[0] = '%'; vs[1] = *f; vs[2] = 0; vl = 2; }
                            int pad = width > vl ? width - vl : 0;
                            if (left) { print(vs); for (int k = 0; k < pad; k++) print(" "); }
                            else if (zero && numeric) {
                                if (vs[0] == '-') { print("-"); for (int k = 0; k < pad; k++) print("0"); print(vs + 1); }
                                else { for (int k = 0; k < pad; k++) print("0"); print(vs); }
                            } else { for (int k = 0; k < pad; k++) print(" "); print(vs); }
                            if (consumed && ai < ac) ai++;
                        }
                    } else { char s[2] = { *f, 0 }; print(s); }
                }
                if (!(has_spec && ai < ac && ai > start_ai)) break;
            }
        } else if (startswith(line, "sleep ")) {
            const char *p = line + 6; while (*p == ' ') p++;
            long ms = 0; while (*p >= '0' && *p <= '9') { ms = ms * 10 + (*p++ - '0'); if (ms > 300) ms = 300; }
            ms *= 1000;
            if (*p == '.' && p[1] >= '0' && p[1] <= '9') ms += (p[1] - '0') * 100;
            for (long slept = 0; slept < ms; ) {
                int chunk = (ms - slept) > 50 ? 50 : (int)(ms - slept);
                sys_sleep(chunk); slept += chunk;
                int k = sys_pollkey();
                if (k == 0x83 || k == 27) { print("^C\n"); g_status = 130; break; }
            }
        } else if (startswith(line, "tee ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            char tav[8][64]; int tac = 0;
            while (*p && tac < 8) {
                int q = 0; while (*p && *p != ' ' && q < 63) tav[tac][q++] = *p++;
                tav[tac][q] = 0; sh_unprot_buf(tav[tac]); tac++;
                while (*p == ' ') p++;
            }
            if (tac < 2) print("usage: cmd | tee <file>...\n");
            else {
                long n; char *buf = slurp(tav[tac - 1], &n);
                if (buf) {
                    for (int i = 0; i < tac - 1; i++) sys_writefile(tav[i], buf, (unsigned long)n);
                    buf[n] = 0; print(buf);
                    free(buf);
                }
            }
        } else if (startswith(line, "xargs ")) {
            const char *p = line + 6; while (*p == ' ') p++;
            const char *lastw = 0, *scan = p;
            while (*scan) { while (*scan == ' ') scan++; if (!*scan) break; lastw = scan; while (*scan && *scan != ' ') scan++; }
            if (!lastw || lastw == p) { print("usage: cmd | xargs <command>...\n"); }
            else {
                char infile[64]; int q = 0; while (lastw[q] && lastw[q] != ' ' && q < 63) { infile[q] = lastw[q]; q++; } infile[q] = 0; sh_unprot_buf(infile);
                long n; char *buf = slurp(infile, &n);
                if (buf) {
                    buf[n] = 0;
                    char built[1024]; int bo = 0;
                    for (const char *c = p; c < lastw && bo < 1000; c++) built[bo++] = *c;
                    while (bo > 0 && built[bo-1] == ' ') bo--;
                    const char *w = buf;
                    while (*w && bo < 1000) {
                        while (*w == ' ' || *w == '\n' || *w == '\t' || *w == '\r') w++;
                        if (!*w) break;
                        built[bo++] = ' ';
                        while (*w && *w != ' ' && *w != '\n' && *w != '\t' && *w != '\r' && bo < 1000) built[bo++] = *w++;
                    }
                    built[bo] = 0; free(buf);
                    run_input_line(built, cwd);
                }
            }
        } else if (startswith(line, "cowsay ")) {
            char *msg = line + 7; sh_unprot_buf(msg); int len = 0; while (msg[len]) len++;
            print(" "); for (int i = 0; i < len + 2; i++) print("_"); print("\n");
            print("< "); print(msg); print(" >\n");
            print(" "); for (int i = 0; i < len + 2; i++) print("-"); print("\n");
            print("        \\   ^__^\n");
            print("         \\  (oo)\\_______\n");
            print("            (__)\\       )\\/\\\n");
            print("                ||----w |\n");
            print("                ||     ||\n");
        } else if (streq(line, "fortune")) {
            static const char *fortunes[] = {
                "The best way to predict the future is to invent it.  -Alan Kay",
                "Premature optimization is the root of all evil.  -Knuth",
                "There are 2 hard problems in CS: cache invalidation, naming things, and off-by-one errors.",
                "Talk is cheap. Show me the code.  -Linus Torvalds",
                "Simplicity is the ultimate sophistication.  -da Vinci",
                "Weeks of coding can save hours of planning.",
                "It works on my machine.",
                "First, solve the problem. Then, write the code.  -John Johnson",
                "Any sufficiently advanced technology is indistinguishable from magic.  -Clarke",
                "A user interface is like a joke: if you have to explain it, it is not that good.",
            };
            int fn = (int)(sizeof(fortunes) / sizeof(fortunes[0]));
            print(fortunes[shroll() % (unsigned)fn]); print("\n");
        } else if (streq(line, "genpass") || startswith(line, "genpass ")) {
            int n = 16;
            if (line[7] == ' ') { const char *p = line + 8; while (*p == ' ') p++; if (*p >= '0' && *p <= '9') { n = 0; while (*p >= '0' && *p <= '9' && n < 1000) n = n * 10 + (*p++ - '0'); } }
            if (n < 1) n = 16;
            if (n > 64) n = 64;
            static const char gcs[] = "abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789!@#$%&*";
            int gl = (int)sizeof(gcs) - 1;
            char gp[66]; for (int i = 0; i < n; i++) gp[i] = gcs[shroll() % (unsigned)gl]; gp[n] = 0;
            print("  "); print(gp); print("\n");
        } else if (streq(line, "uuidgen")) {
            static const char uhx[] = "0123456789abcdef";
            char u[37]; int j = 0;
            for (int i = 0; i < 36; i++) {
                if (i==8 || i==13 || i==18 || i==23) u[j++] = '-';
                else if (i==14) u[j++] = '4';
                else if (i==19) u[j++] = uhx[8 + (shroll() % 4)];
                else u[j++] = uhx[shroll() % 16];
            }
            u[j] = 0;
            print("  "); print(u); print("\n");
        } else if (streq(line, "ascii")) {
            for (int c = 32; c <= 126; c++) {
                char nb[8]; itoa_simple(c, nb);
                if (c < 100) print(" ");
                print(nb); print(" ");
                char cb[2] = { (char)c, 0 }; print(cb);
                print("  ");
                if ((c - 31) % 6 == 0) print("\n");
            }
            print("\n");
        } else if (startswith(line, "roman ")) {
            const char *p = line + 6; while (*p == ' ') p++;
            int n = 0; while (*p >= '0' && *p <= '9' && n < 100000) n = n * 10 + (*p++ - '0');
            if (n < 1 || n > 3999) print("usage: roman <1-3999>\n");
            else {
                static const int vals[] = { 1000,900,500,400,100,90,50,40,10,9,5,4,1 };
                static const char *syms[] = { "M","CM","D","CD","C","XC","L","XL","X","IX","V","IV","I" };
                print("  ");
                for (int i = 0; i < 13; i++) while (n >= vals[i]) { print(syms[i]); n -= vals[i]; }
                print("\n");
            }
        } else if (startswith(line, "base ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            unsigned long n = 0; int any = 0;
            while (*p >= '0' && *p <= '9') { if (n < 100000000000000000UL) n = n * 10 + (unsigned)(*p - '0'); p++; any = 1; }
            if (!any) print("usage: base <decimal>   (e.g. base 255)\n");
            else {
                print("  bin "); print_base(n, 2);
                print("  oct "); print_base(n, 8);
                print("  hex "); print_base(n, 16);
                print("\n");
            }
        } else if (startswith(line, "gcd ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            long a = 0; while (*p >= '0' && *p <= '9' && a < 100000000L) a = a * 10 + (*p++ - '0');
            while (*p == ' ') p++;
            long b = 0; while (*p >= '0' && *p <= '9' && b < 100000000L) b = b * 10 + (*p++ - '0');
            if (a < 1 || b < 1) print("usage: gcd <a> <b>   (e.g. gcd 12 18)\n");
            else {
                long x = a, y = b; while (y) { long t = x % y; x = y; y = t; }
                print("  gcd="); printl(x);
                print("  lcm="); printl(a / x * b);
                print("\n");
            }
        } else if (startswith(line, "primes ")) {
            const char *p = line + 7; while (*p == ' ') p++;
            int n = 0; while (*p >= '0' && *p <= '9' && n < 100000) n = n * 10 + (*p++ - '0');
            if (n < 2 || n > 10000) print("usage: primes <2-10000>\n");
            else {
                char nb[12]; print("  ");
                for (int k = 2; k <= n; k++) {
                    int prime = 1;
                    for (int d = 2; d * d <= k; d++) if (k % d == 0) { prime = 0; break; }
                    if (prime) { itoa_simple(k, nb); print(nb); print(" "); }
                }
                print("\n");
            }
        } else if (startswith(line, "rot13 ")) {
            char *p = line + 6; sh_unprot_buf(p);
            char out[256]; int i = 0;
            while (*p && i < 255) {
                char c = *p++;
                if (c >= 'A' && c <= 'Z') out[i++] = (char)((c - 'A' + 13) % 26 + 'A');
                else if (c >= 'a' && c <= 'z') out[i++] = (char)((c - 'a' + 13) % 26 + 'a');
                else out[i++] = c;
            }
            out[i] = 0;
            print("  "); print(out); print("\n");
        } else if (startswith(line, "fizzbuzz ")) {
            const char *p = line + 9; while (*p == ' ') p++;
            int n = 0; while (*p >= '0' && *p <= '9' && n < 10000) n = n * 10 + (*p++ - '0');
            if (n < 1 || n > 1000) print("usage: fizzbuzz <1-1000>\n");
            else {
                char nb[12]; print("  ");
                for (int k = 1; k <= n; k++) {
                    if (k % 15 == 0) print("FizzBuzz");
                    else if (k % 3 == 0) print("Fizz");
                    else if (k % 5 == 0) print("Buzz");
                    else { itoa_simple(k, nb); print(nb); }
                    print(" ");
                }
                print("\n");
            }
        } else if (startswith(line, "dec ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            int base = 10;
            if (p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) { base = 16; p += 2; }
            else if (p[0] == '0' && (p[1] == 'b' || p[1] == 'B')) { base = 2; p += 2; }
            else if (p[0] == '0' && (p[1] == 'o' || p[1] == 'O')) { base = 8; p += 2; }
            unsigned long v = 0; int any = 0;
            while (*p) {
                char c = *p; int d;
                if (c >= '0' && c <= '9') d = c - '0';
                else if (c >= 'a' && c <= 'f') d = c - 'a' + 10;
                else if (c >= 'A' && c <= 'F') d = c - 'A' + 10;
                else break;
                if (d >= base) break;
                if (v > 1000000000000000000UL) break;
                v = v * (unsigned)base + (unsigned)d; any = 1; p++;
            }
            if (!any) print("usage: dec <0x.. | 0b.. | 0o.. | decimal>\n");
            else { print("  "); print_base(v, 10); print("\n"); }
        } else if (startswith(line, "fib ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            int n = 0; while (*p >= '0' && *p <= '9' && n < 1000) n = n * 10 + (*p++ - '0');
            if (n > 90) print("fib: max 90 (fib(91)+ overflows 64-bit)\n");
            else {
                long a = 0, b = 1;
                for (int i = 0; i < n; i++) { long t = a + b; a = b; b = t; }
                print("  "); printl(a); print("\n");
            }
        } else if (startswith(line, "stats ")) {
            const char *p = line + 6;
            long mn = 0, mx = 0, sum = 0; int cnt = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (*p < '0' || *p > '9') break;
                long v = 0; while (*p >= '0' && *p <= '9') { if (v < 1000000000000L) v = v * 10 + (*p - '0'); p++; }
                if (cnt == 0) { mn = mx = v; } else { if (v < mn) mn = v; if (v > mx) mx = v; }
                sum += v; cnt++;
            }
            if (cnt == 0) print("usage: stats <n1> <n2> ...\n");
            else {
                print("  count="); printl(cnt);
                print("  min="); printl(mn);
                print("  max="); printl(mx);
                print("  sum="); printl(sum);
                print("\n");
            }
        } else if (startswith(line, "size ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            long b = 0; int any = 0;
            while (*p >= '0' && *p <= '9') { if (b < 100000000000000L) b = b * 10 + (*p - '0'); p++; any = 1; }
            if (!any) print("usage: size <bytes>   (e.g. size 1536000)\n");
            else {
                long gb = b/1073741824, mb = (b%1073741824)/1048576, kb = (b%1048576)/1024, by = b%1024;
                print("  ");
                if (gb) { printl(gb); print(" GB "); }
                if (gb || mb) { printl(mb); print(" MB "); }
                if (gb || mb || kb) { printl(kb); print(" KB "); }
                printl(by); print(" B\n");
            }
        } else if (startswith(line, "unmorse ")) {
            char *p = line + 8; sh_unprot_buf(p);
            static const char *codes[] = { ".-","-...","-.-.","-..",".","..-.","--.","....","..",".---","-.-",".-..","--","-.","---",".--.","--.-",".-.","...","-","..-","...-",".--","-..-","-.--","--..","-----",".----","..---","...--","....-",".....","-....","--...","---..","----." };
            static const char *letters = "abcdefghijklmnopqrstuvwxyz0123456789";
            char out[256]; int oi = 0;
            while (*p && oi < 255) {
                if (*p == '/') { out[oi++] = ' '; p++; continue; }
                if (*p == ' ') { p++; continue; }
                char tok[12]; int ti = 0;
                while ((*p == '.' || *p == '-') && ti < 11) tok[ti++] = *p++;
                tok[ti] = 0;
                if (ti == 0) { p++; continue; }
                for (int i = 0; i < 36; i++) {
                    const char *c = codes[i], *t = tok;
                    while (*c && *t && *c == *t) { c++; t++; }
                    if (!*c && !*t) { out[oi++] = letters[i]; break; }
                }
            }
            out[oi] = 0;
            print("  "); print(out); print("\n");
        } else if (startswith(line, "unhex ")) {
            const char *p = line + 6; while (*p == ' ') p++;
            char out[256]; int oi = 0;
            while (*p && oi < 255) {
                int hi = (*p>='0'&&*p<='9') ? *p-'0' : (*p>='a'&&*p<='f') ? *p-'a'+10 : (*p>='A'&&*p<='F') ? *p-'A'+10 : -1;
                if (hi < 0) { p++; continue; }
                p++;
                int lo = (*p>='0'&&*p<='9') ? *p-'0' : (*p>='a'&&*p<='f') ? *p-'a'+10 : (*p>='A'&&*p<='F') ? *p-'A'+10 : -1;
                if (lo < 0) break;
                p++;
                out[oi++] = (char)(hi * 16 + lo);
            }
            out[oi] = 0;
            print("  "); print(out); print("\n");
        } else if (startswith(line, "unbase64 ")) {
            const char *p = line + 9; while (*p == ' ') p++;
            char out[256]; int oi = 0, acc = 0, bits = 0;
            while (*p && oi < 255) {
                char c = *p++; int v;
                if (c >= 'A' && c <= 'Z') v = c - 'A';
                else if (c >= 'a' && c <= 'z') v = c - 'a' + 26;
                else if (c >= '0' && c <= '9') v = c - '0' + 52;
                else if (c == '+') v = 62;
                else if (c == '/') v = 63;
                else if (c == '=') break;
                else continue;
                acc = (acc << 6) | v; bits += 6;
                if (bits >= 8) { bits -= 8; out[oi++] = (char)((acc >> bits) & 0xFF); }
            }
            out[oi] = 0;
            print("  "); print(out); print("\n");
        } else if (startswith(line, "cmp ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            char f1[64]; int j = 0; while (*p && *p != ' ' && j < 63) f1[j++] = *p++; f1[j] = 0; sh_unprot_buf(f1);
            while (*p == ' ') p++;
            char f2[64]; j = 0; while (*p && *p != ' ' && j < 63) f2[j++] = *p++; f2[j] = 0; sh_unprot_buf(f2);
            if (!f1[0] || !f2[0]) { print("usage: cmp <file1> <file2>\n"); g_status = 2; }
            else {
                long n1; char *b1 = slurp(f1, &n1);
                long n2; char *b2 = slurp(f2, &n2);
                if (!b1)      { perr("cmp: no such file: "); print(f1); print("\n"); g_status = 2; }
                else if (!b2) { perr("cmp: no such file: "); print(f2); print("\n"); g_status = 2; }
                else {
                    long i1 = 0, i2 = 0; int lineno = 1, differ = 0;
                    while (i1 < n1 || i2 < n2) {
                        long s1 = i1; while (i1 < n1 && b1[i1] != '\n') i1++; long e1 = i1; if (i1 < n1) i1++;
                        long s2 = i2; while (i2 < n2 && b2[i2] != '\n') i2++; long e2 = i2; if (i2 < n2) i2++;
                        long l1 = e1 - s1, l2 = e2 - s2; int same = (l1 == l2);
                        for (long k = 0; same && k < l1; k++) if (b1[s1 + k] != b2[s2 + k]) same = 0;
                        if (!same) {
                            char t[256]; long k;
                            print("  line "); printl(lineno); print(" differs:\n");
                            print("  < "); for (k = 0; k < l1 && k < 255; k++) t[k] = b1[s1 + k]; t[k] = 0; print(t); print("\n");
                            print("  > "); for (k = 0; k < l2 && k < 255; k++) t[k] = b2[s2 + k]; t[k] = 0; print(t); print("\n");
                            differ = 1; break;
                        }
                        lineno++;
                    }
                    if (!differ) print("  files are identical\n");
                    g_status = differ ? 1 : 0;
                }
                free(b1); free(b2);
            }
        } else if (startswith(line, "strings ")) {
            const char *p = line + 8; int any = 0, fc = 0;
            { const char *cq = p; while (*cq) { while (*cq==' ') cq++; if (!*cq) break; fc++; while (*cq && *cq!=' ') cq++; } }
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[64]; int j = 0; while (*p && *p != ' ' && j < 63) name[j++] = *p++; name[j] = 0; sh_unprot_buf(name);
                any = 1;
                long n; char *buf = slurp(name, &n);
                if (!buf) { perr("strings: no such file: "); print(name); print("\n"); continue; }
                if (fc > 1) { print("==> "); print(name); print(" <==\n"); }
                char run[80]; int rl = 0;
                for (long i = 0; i < n; i++) {
                    char c = buf[i];
                    if (c >= 32 && c < 127) { if (rl < 79) run[rl++] = c; }
                    else { if (rl >= 4) { run[rl] = 0; print("  "); print(run); print("\n"); } rl = 0; }
                }
                if (rl >= 4) { run[rl] = 0; print("  "); print(run); print("\n"); }
                free(buf);
            }
            if (!any) print("usage: strings <file>...\n");
        } else if (startswith(line, "basename ")) {
            const char *p = line + 9; while (*p == ' ') p++;
            char path[160]; int pl = 0; while (p[pl] && p[pl] != ' ' && pl < 159) { path[pl] = p[pl]; pl++; } path[pl] = 0; sh_unprot_buf(path);
            const char *sp = p + pl; while (*sp == ' ') sp++;
            char suf[64]; int sl = 0; while (*sp && *sp != ' ' && sl < 63) suf[sl++] = *sp++; suf[sl] = 0; sh_unprot_buf(suf);
            while (pl > 1 && path[pl-1] == '/') path[--pl] = 0;
            int last = -1; for (int i = 0; i < pl; i++) if (path[i] == '/') last = i;
            char *base = last >= 0 ? path + last + 1 : path;
            if (sl > 0) { int bl = 0; while (base[bl]) bl++; if (bl > sl && streq(base + bl - sl, suf)) base[bl - sl] = 0; }
            print("  "); print(base); print("\n");
        } else if (startswith(line, "dirname ")) {
            const char *p = line + 8; while (*p == ' ') p++;
            char path[160]; int pl = 0; while (p[pl] && p[pl] != ' ' && pl < 159) { path[pl] = p[pl]; pl++; } path[pl] = 0; sh_unprot_buf(path);
            int last = -1; for (int i = 0; i < pl; i++) if (path[i] == '/') last = i;
            if (last < 0) print("  .\n");
            else if (last == 0) print("  /\n");
            else { path[last] = 0; print("  "); print(path); print("\n"); }
        } else if (startswith(line, "paste ")) {
            const char *p = line + 6; while (*p == ' ') p++;
            char delim = '\t';
            if (p[0] == '-' && p[1] == 'd') { p += 2; while (*p == ' ') p++; if (*p) delim = *p++; while (*p == ' ') p++; }
            char f1[64]; int j = 0; while (*p && *p != ' ' && j < 63) f1[j++] = *p++; f1[j] = 0; sh_unprot_buf(f1);
            while (*p == ' ') p++;
            char f2[64]; j = 0; while (*p && *p != ' ' && j < 63) f2[j++] = *p++; f2[j] = 0; sh_unprot_buf(f2);
            if (!f1[0] || !f2[0]) { print("usage: paste [-dX] <file1> <file2>\n"); }
            else {
                long n1, n2; char *c1 = slurp(f1, &n1); char *c2 = slurp(f2, &n2);
                if (!c1)      { perr("paste: no such file: "); print(f1); print("\n"); }
                else if (!c2) { perr("paste: no such file: "); print(f2); print("\n"); }
                else {
                    long i1 = 0, i2 = 0;
                    while (i1 < n1 || i2 < n2) {
                        long s1 = i1; while (i1 < n1 && c1[i1] != '\n') i1++; long e1 = i1; if (i1 < n1) i1++;
                        long s2 = i2; while (i2 < n2 && c2[i2] != '\n') i2++; long e2 = i2; if (i2 < n2) i2++;
                        char t[160]; long k, q = 0;
                        for (k = s1; k < e1 && q < 78; k++) t[q++] = c1[k];
                        t[q++] = delim;
                        for (k = s2; k < e2 && q < 158; k++) t[q++] = c2[k];
                        t[q] = 0; print("  "); print(t); print("\n");
                    }
                }
                free(c1); free(c2);
            }
        } else if (startswith(line, "comm ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            char f1[64]; int j = 0; while (*p && *p != ' ' && j < 63) f1[j++] = *p++; f1[j] = 0; sh_unprot_buf(f1);
            while (*p == ' ') p++;
            char f2[64]; j = 0; while (*p && *p != ' ' && j < 63) f2[j++] = *p++; f2[j] = 0; sh_unprot_buf(f2);
            if (!f1[0] || !f2[0]) { print("usage: comm <file1> <file2>  (sorted; < only-1, > only-2, = both)\n"); }
            else {
                long n1, n2; char *c1 = slurp(f1, &n1); char *c2 = slurp(f2, &n2);
                if (!c1)      { perr("comm: no such file: "); print(f1); print("\n"); }
                else if (!c2) { perr("comm: no such file: "); print(f2); print("\n"); }
                else {
                    long i1 = 0, i2 = 0;
                    while (i1 < n1 || i2 < n2) {
                        int haveA = i1 < n1, haveB = i2 < n2;
                        long a_s = i1, a_e = i1; if (haveA) { while (a_e < n1 && c1[a_e] != '\n') a_e++; }
                        long b_s = i2, b_e = i2; if (haveB) { while (b_e < n2 && c2[b_e] != '\n') b_e++; }
                        long a_next = a_e < n1 ? a_e + 1 : a_e, b_next = b_e < n2 ? b_e + 1 : b_e;
                        int rel;
                        if (haveA && !haveB) rel = -1;
                        else if (!haveA && haveB) rel = 1;
                        else { long la = a_e - a_s, lb = b_e - b_s, m = la < lb ? la : lb; rel = 0;
                            for (long k = 0; k < m; k++) if (c1[a_s+k] != c2[b_s+k]) { rel = c1[a_s+k] < c2[b_s+k] ? -1 : 1; break; }
                            if (rel == 0 && la != lb) rel = la < lb ? -1 : 1; }
                        char t[160]; long k, q = 0; long s = rel > 0 ? b_s : a_s, e = rel > 0 ? b_e : a_e; char *src = rel > 0 ? c2 : c1;
                        for (k = s; k < e && q < 157; k++) t[q++] = src[k]; t[q] = 0;
                        print(rel < 0 ? "  < " : rel > 0 ? "  > " : "  = "); print(t); print("\n");
                        if (rel <= 0) i1 = a_next;
                        if (rel >= 0) i2 = b_next;
                    }
                }
                free(c1); free(c2);
            }
        } else if (startswith(line, "diff ")) {
            const char *p = line + 5; while (*p == ' ') p++;
            char f1[64]; int j = 0; while (*p && *p != ' ' && j < 63) f1[j++] = *p++; f1[j] = 0; sh_unprot_buf(f1);
            while (*p == ' ') p++;
            char f2[64]; j = 0; while (*p && *p != ' ' && j < 63) f2[j++] = *p++; f2[j] = 0; sh_unprot_buf(f2);
            if (!f1[0] || !f2[0]) { print("usage: diff <file1> <file2>  (line edit: - removed, + added)\n"); g_status = 2; }
            else {
                long n1, n2; char *d1 = slurp(f1, &n1); char *d2 = slurp(f2, &n2);
                if (!d1) { print("diff: "); print(f1); print(": no such file\n"); g_status = 2; }
                else if (!d2) { print("diff: "); print(f2); print(": no such file\n"); g_status = 2; }
                else {
                    static int as[129], ae[129], bs[129], be[129];
                    static short L[129][129];
                    int na = 0, nb = 0, i;
                    for (i = 0; i < n1 && na < 128; na++) { as[na] = i; while (i < n1 && d1[i] != '\n') i++; ae[na] = i; if (i < n1) i++; }
                    for (i = 0; i < n2 && nb < 128; nb++) { bs[nb] = i; while (i < n2 && d2[i] != '\n') i++; be[nb] = i; if (i < n2) i++; }
                    for (int a = na; a >= 0; a--) for (int b = nb; b >= 0; b--) {
                        if (a == na || b == nb) { L[a][b] = 0; continue; }
                        int la = ae[a]-as[a], lb = be[b]-bs[b], eq = (la == lb), k;
                        for (k = 0; eq && k < la; k++) if (d1[as[a]+k] != d2[bs[b]+k]) eq = 0;
                        if (eq) L[a][b] = (short)(L[a+1][b+1] + 1);
                        else    L[a][b] = L[a+1][b] >= L[a][b+1] ? L[a+1][b] : L[a][b+1];
                    }
                    int a = 0, b = 0, diffs = 0;
                    while (a < na || b < nb) {
                        char t[160]; int k, q = 0; int eq = 0;
                        if (a < na && b < nb) {
                            int la = ae[a]-as[a], lb = be[b]-bs[b]; eq = (la == lb);
                            for (k = 0; eq && k < la; k++) if (d1[as[a]+k] != d2[bs[b]+k]) eq = 0;
                        }
                        if (a < na && b < nb && eq) {
                            for (k = as[a]; k < ae[a] && q < 157; k++) t[q++] = d1[k]; t[q] = 0;
                            sys_setcolor(8); print("  "); print(t); sys_setcolor(0); print("\n"); a++; b++;
                        } else if (b >= nb || (a < na && L[a+1][b] >= L[a][b+1])) {
                            for (k = as[a]; k < ae[a] && q < 157; k++) t[q++] = d1[k]; t[q] = 0;
                            sys_setcolor(2); print("- "); print(t); sys_setcolor(0); print("\n"); a++; diffs++;
                        } else {
                            for (k = bs[b]; k < be[b] && q < 157; k++) t[q++] = d2[k]; t[q] = 0;
                            sys_setcolor(9); print("+ "); print(t); sys_setcolor(0); print("\n"); b++; diffs++;
                        }
                    }
                    if (!diffs) print("(files are identical)\n");
                    if (na >= 128 || nb >= 128) print("(diff truncated at 128 lines/file)\n");
                    g_status = diffs ? 1 : 0;
                }
                free(d1); free(d2);
            }
        } else if (startswith(line, "get ")) {
            char host[64], path[160]; int i = 0; char *p = line + 4;
            while (*p == ' ') p++;
            int secure = 0;
            if (startswith(p, "https://")) { secure = 1; p += 8; }
            else if (startswith(p, "http://")) { p += 7; }
            while (*p && *p != ' ' && *p != '/' && i < 63) host[i++] = *p++;
            host[i] = 0; sh_unprot_buf(host);
            if (*p == '/' || *p == ' ') {
                if (*p == ' ') p++;
                int j = 0; while (*p && j < 159) path[j++] = *p++; path[j] = 0;
            } else { path[0] = '/'; path[1] = 0; }
            sh_unprot_buf(path);
            if (host[0] == 0) { print("usage: get [http(s)://]<host>[/path]\n"); }
            else {
                static char resp[8192];
                print(secure ? "fetching https://" : "fetching http://"); print(host); print(path); print(" ...\n");
                long n = secure ? sys_https(host, path, resp, sizeof(resp) - 1)
                                : sys_http(host, path, resp, sizeof(resp) - 1);
                if (n < 0) print("get: failed (no net/DNS/connect)\n");
                else {
                    resp[n] = 0;
                    char num[12]; itoa_simple((int)n, num);
                    print("--- "); print(num); print(" bytes ---\n");
                    print(resp); print("\n");
                }
            }
        } else if (startswith(line, "wsget ")) {
            char url[256]; int i = 0; char *p = line + 6;
            while (*p == ' ') p++;
            while (*p && *p != ' ' && i < 255) url[i++] = *p++;
            url[i] = 0; sh_unprot_buf(url);
            while (*p == ' ') p++;
            char msg[256]; int j = 0; while (*p && j < 255) msg[j++] = *p++; msg[j] = 0; sh_unprot_buf(msg);
            if (msg[0] == 0) { msg[0] = 'h'; msg[1] = 'i'; msg[2] = 0; }
            if (url[0] == 0) { print("usage: wsget ws://<host>[:port][/path] [message]\n"); }
            else {
                int status = 0; char num[12];
                long id = sys_ws_open(url, &status);
                if (id < 0) {
                    print("wsget: connect/handshake failed (status "); itoa_simple(status, num); print(num); print(")\n");
                } else {
                    char sbuf[300]; int sl = 0;
                    unsigned char pay[256]; int pl2 = 0, op = 1;
                    if ((msg[0]=='0') && (msg[1]=='x' || msg[1]=='X')) {
                        op = 2;
                        for (const char *h = msg + 2; h[0] && h[1] && pl2 < 256; h += 2) {
                            int hi = (h[0]<='9')?h[0]-'0':(h[0]|32)-'a'+10, lo = (h[1]<='9')?h[1]-'0':(h[1]|32)-'a'+10;
                            pay[pl2++] = (unsigned char)((hi << 4) | lo);
                        }
                    } else {
                        while (msg[pl2] && pl2 < 256) { pay[pl2] = (unsigned char)msg[pl2]; pl2++; }
                    }
                    sbuf[sl++] = (char)op;
                    sbuf[sl++] = (char)(pl2 & 0xff);        sbuf[sl++] = (char)((pl2 >> 8) & 0xff);
                    sbuf[sl++] = (char)((pl2 >> 16) & 0xff); sbuf[sl++] = (char)((pl2 >> 24) & 0xff);
                    for (int m2 = 0; m2 < pl2 && sl < 299; m2++) sbuf[sl++] = (char)pay[m2];
                    static char out[8192]; int nrecv = 0;
                    long rb = sys_ws_exchange((int)id, sbuf, sl, out, sizeof out, &nrecv);
                    if (rb < 0) { print("wsget: exchange failed\n"); }
                    else {
                        print("wsget: connected (status "); itoa_simple(status, num); print(num);
                        print("), replies="); itoa_simple(nrecv, num); print(num); print(":\n");
                        const unsigned char *q = (const unsigned char *)out; int off = 0;
                        for (int k = 0; k < nrecv && off + 5 <= rb; k++) {
                            int op = q[off];
                            int L = (int)((unsigned)q[off+1] | ((unsigned)q[off+2] << 8) |
                                          ((unsigned)q[off+3] << 16) | ((unsigned)q[off+4] << 24));
                            off += 5; if (L < 0 || off + L > rb) break;
                            if (op == 2) {
                                print("  <- (binary "); itoa_simple(L, num); print(num); print(" bytes) ");
                                for (int b = 0; b < L; b++) {
                                    const char *H = "0123456789abcdef"; char hx[3];
                                    hx[0] = H[(q[off+b] >> 4) & 0xf]; hx[1] = H[q[off+b] & 0xf]; hx[2] = 0; print(hx);
                                }
                                print("\n");
                            } else {
                                char t[512]; int tl = L < 511 ? L : 511;
                                for (int b = 0; b < tl; b++) t[b] = (char)q[off+b]; t[tl] = 0;
                                print("  <- "); print(t); print("\n");
                            }
                            off += L;
                        }
                    }
                }
            }
        } else if (streq(line, "wsserve") || startswith(line, "wsserve ")) {
            const char *p = streq(line, "wsserve") ? "" : line + 7;
            while (*p == ' ') p++;
            int port = 0; while (*p >= '0' && *p <= '9') port = port * 10 + (*p++ - '0');
            if (port <= 0) port = 8080;
            char num[12]; itoa_simple(port, num);
            print("wsserve: listening for one WebSocket client on port "); print(num); print(" (~60s)...\n");
            char last[256]; int nf = 0;
            long r = sys_ws_serve(port, last, sizeof last, &nf);
            if (r < 0) { print("wsserve: no client connected / not a WebSocket handshake\n"); g_status = 1; }
            else {
                itoa_simple(nf, num);
                print("wsserve: served 1 client, echoed "); print(num); print(" frame(s)");
                if (nf > 0) { print("; last message: \""); print(last); print("\""); }
                print("\n");
            }
        } else if (startswith(line, "headers ")) {
            char host[64], path[160]; int i = 0; char *p = line + 8;
            while (*p == ' ') p++;
            int secure = 0;
            if (startswith(p, "https://")) { secure = 1; p += 8; }
            else if (startswith(p, "http://")) { p += 7; }
            while (*p && *p != ' ' && *p != '/' && i < 63) host[i++] = *p++; host[i] = 0; sh_unprot_buf(host);
            if (*p == '/') { int j = 0; while (*p && *p != ' ' && j < 159) path[j++] = *p++; path[j] = 0; }
            else { path[0] = '/'; path[1] = 0; }
            sh_unprot_buf(path);
            if (host[0] == 0) { print("usage: headers [http(s)://]<host>[/path]\n"); }
            else {
                static char resp[2048];
                print(secure ? "headers https://" : "headers http://"); print(host); print(path); print(" ...\n");
                long n = secure ? sys_https(host, path, resp, sizeof(resp) - 1)
                                : sys_http(host, path, resp, sizeof(resp) - 1);
                if (n < 0) print("headers: failed (no net/DNS/connect)\n");
                else {
                    int end = (int)n;
                    for (int t = 0; t + 3 < (int)n; t++)
                        if (resp[t]=='\r'&&resp[t+1]=='\n'&&resp[t+2]=='\r'&&resp[t+3]=='\n') { end = t + 2; break; }
                    resp[end] = 0;
                    print(resp); print("\n");
                }
            }
        } else if (startswith(line, "wget ")) {
            char host[64], path[160], out[32];
            char *p = line + 5; while (*p == ' ') p++;
            int secure = 0;
            if (startswith(p, "https://")) { secure = 1; p += 8; }
            else if (startswith(p, "http://")) { p += 7; }
            int i = 0; while (*p && *p != ' ' && *p != '/' && i < 63) host[i++] = *p++; host[i] = 0; sh_unprot_buf(host);
            if (*p == '/') { int j = 0; while (*p && *p != ' ' && j < 159) path[j++] = *p++; path[j] = 0; }
            else { path[0] = '/'; path[1] = 0; }
            sh_unprot_buf(path);
            while (*p == ' ') p++;
            int k = 0; while (*p && *p != ' ' && k < 31) out[k++] = *p++; out[k] = 0; sh_unprot_buf(out);
            if (host[0] == 0 || out[0] == 0) { print("usage: wget [http(s)://]<host>[/path] <outfile>\n"); }
            else {
                char *wbuf = malloc(1u << 20);
                print(secure ? "downloading https://" : "downloading http://"); print(host); print(path); print(" ...\n");
                long n = !wbuf ? -1 : (secure ? sys_https(host, path, wbuf, (1u << 20) - 1)
                                              : sys_http(host, path, wbuf, (1u << 20) - 1));
                if (n < 0) { print("wget: failed (no net/DNS/connect, or out of memory)\n"); }
                else {
                    int bo = 0;
                    for (int t = 0; t + 3 < (int)n; t++)
                        if (wbuf[t]=='\r'&&wbuf[t+1]=='\n'&&wbuf[t+2]=='\r'&&wbuf[t+3]=='\n') { bo = t + 4; break; }
                    long bl = n - bo;
                    if (sys_writefile(out, wbuf + bo, (unsigned long)bl) < 0) print("wget: write failed\n");
                    else {
                        char num[12]; itoa_simple((int)bl, num);
                        print("saved "); print(num); print(" bytes to "); print(out); print("\n");
                    }
                }
                free(wbuf);
            }
        } else if (startswith(line, "browse ")) {
            sh_unprot_buf(line + 7);
            if (ustrlen(line + 7) > 127) {
                perr("browse: the address is longer than 127 bytes\n");
                g_status = 1;
            } else {
                sys_browse(line + 7);
                print("opening browser: "); print(line + 7); print("\n");
            }
        } else if (streq(line, "apps")) {
            char b[256];
            if (sys_apps(b, sizeof(b)) > 0) {
                print("apps: "); print(b); print("\n");
                print("(launch: run <name>, or the F9 Apps menu)\n");
            } else print("apps: (none)\n");
        } else if (startswith(line, "play ")) {
            char *f = line + 5; while (*f == ' ') f++;
            char fn[64]; int fi = 0; while (*f && *f != ' ' && fi < 63) fn[fi++] = *f++; fn[fi] = 0; sh_unprot_buf(fn);
            if (!fn[0]) print("usage: play <file.wav>\n");
            else print(sys_playbg(fn) == 0 ? "play: started in the background ('stop' to halt)\n"
                                           : "play: not a 16-bit PCM WAV (or no file)\n");
        } else if (streq(line, "stop")) {
            sys_audiostop();
            print("stopped\n");
        } else if (startswith(line, "tone")) {
            const char *p = line + 4; while (*p == ' ') p++;
            int hz = 0; while (*p >= '0' && *p <= '9') hz = hz * 10 + (*p++ - '0');
            while (*p == ' ') p++;
            int ms = 0; while (*p >= '0' && *p <= '9') ms = ms * 10 + (*p++ - '0');
            if (hz <= 0) hz = 440;
            if (ms <= 0) ms = 400;
            if (ms > 5000) ms = 5000;
            int nframes = 48 * ms;
            short *buf = malloc((unsigned long)nframes * 4);
            if (!buf) print("tone: out of memory\n");
            else {
                int period = 48000 / hz; if (period < 2) period = 2;
                for (int i = 0; i < nframes; i++) {
                    short s = ((i % period) < period / 2) ? 8000 : -8000;
                    buf[i * 2] = s; buf[i * 2 + 1] = s;
                }
                sys_pcm(buf, nframes);
                free(buf);
                print("tone: played\n");
            }
        } else if (startswith(line, "run ")) {
            const char *p = line + 4; while (*p == ' ') p++;
            char prog[64]; int pi = 0; while (*p && *p != ' ' && pi < 63) prog[pi++] = *p++; prog[pi] = 0; sh_unprot_buf(prog);
            while (*p == ' ') p++;
            char arg[64]; int ai = 0; while (*p && *p != ' ' && ai < 63) arg[ai++] = *p++; arg[ai] = 0; sh_unprot_buf(arg);
            long rc = arg[0] ? sys_spawn_arg(prog, arg) : sys_spawn(prog);
            if (rc < 0) print("run: no such program. type 'apps' for the list (or run a disk .elf)\n");
            else { print("launched "); print(prog); print("\n"); }
        } else if (startswith(line, "file ")) {
            char *f = line + 5; int any = 0;
            while (*f) {
                while (*f == ' ') f++;
                if (!*f) break;
                char fn[64]; int fi = 0; while (*f && *f != ' ' && fi < 63) fn[fi++] = *f++; fn[fi] = 0; sh_unprot_buf(fn);
                any = 1;
                static unsigned char b[512];
                long n = sys_readfile(fn, b, sizeof(b));
                if (n < 0) { print(fn); print(": no such file\n"); g_status = 1; }
                else {
                    const char *t;
                    if (n>=8 && b[0]==0x89&&b[1]=='P'&&b[2]=='N'&&b[3]=='G') t = "PNG image";
                    else if (n>=4 && b[0]=='G'&&b[1]=='I'&&b[2]=='F'&&b[3]=='8') t = "GIF image";
                    else if (n>=3 && b[0]==0xFF&&b[1]==0xD8&&b[2]==0xFF) t = "JPEG image";
                    else if (n>=2 && b[0]=='B'&&b[1]=='M') t = "BMP image";
                    else if (n>=4 && b[0]=='<'&&(b[1]|32)=='s'&&(b[2]|32)=='v'&&(b[3]|32)=='g') t = "SVG image";
                    else if (n>=2 && b[0]==0x1F&&b[1]==0x8B) t = "gzip compressed data";
                    else if (n>=4 && b[0]=='P'&&b[1]=='K'&&b[2]==3&&b[3]==4) t = "Zip archive";
                    else if (n>262 && b[257]=='u'&&b[258]=='s'&&b[259]=='t'&&b[260]=='a'&&b[261]=='r') t = "tar archive";
                    else if (n>=18 && b[0]==0x7F&&b[1]=='E'&&b[2]=='L'&&b[3]=='F') t = (b[16]==4) ? "ELF core dump" : "ELF executable";
                    else {
                        int txt = 1;
                        for (long i = 0; i < n; i++) { unsigned char c = b[i];
                            if (!(c=='\n'||c=='\r'||c=='\t'||(c>=32&&c<127))) { txt = 0; break; } }
                        t = txt ? "ASCII text" : "data";
                    }
                    print(fn); print(": "); print(t); print("\n");
                }
            }
            if (!any) print("usage: file <name>...\n");
        } else if (startswith(line, "tar ")) {
            char *t = line + 4; while (*t == ' ') t++;
            char tn[64]; int ti = 0; while (*t && *t != ' ' && ti < 63) tn[ti++] = *t++; tn[ti] = 0; sh_unprot_buf(tn);
            if (tn[0] == 0) print("usage: tar <file.tar|file.tgz>\n");
            else {
                long n = sys_untar(tn);
                if (n < 0) print("tar: failed (not a tar, too big, or missing)\n");
                else { char nb[12]; itoa_simple((int)n, nb); print("tar: extracted "); print(nb); print(" file(s)\n"); }
            }
        } else if (startswith(line, "unzip ")) {
            char *z = line + 6; while (*z == ' ') z++;
            char zn[64]; int zi = 0; while (*z && *z != ' ' && zi < 63) zn[zi++] = *z++; zn[zi] = 0; sh_unprot_buf(zn);
            if (zn[0] == 0) print("usage: unzip <file.zip>\n");
            else {
                long n = sys_unzip(zn);
                if (n < 0) print("unzip: failed (not a .zip, too big, or missing)\n");
                else { char nb[12]; itoa_simple((int)n, nb); print("unzip: extracted "); print(nb); print(" file(s)\n"); }
            }
        } else if (startswith(line, "gzip ")) {
            char src[64]; int i = 0; char *p = line + 5;
            while (*p == ' ') p++;
            while (*p && *p != ' ' && i < 63) src[i++] = *p++;
            src[i] = 0; sh_unprot_buf(src);
            while (*p == ' ') p++;
            char dst[64]; int j = 0;
            if (*p) { while (*p && *p != ' ' && j < 63) dst[j++] = *p++; dst[j] = 0; sh_unprot_buf(dst); }
            else {
                int L = 0; while (src[L]) L++;
                int dot = -1; for (int k = 0; k < L; k++) if (src[k] == '.') dot = k;
                int b = dot >= 0 ? dot : L;
                for (int k = 0; k < b && j < 60; k++) dst[j++] = src[k];
                dst[j++] = '.'; dst[j++] = 'G'; dst[j++] = 'Z'; dst[j] = 0;
            }
            if (src[0] == 0) print("usage: gzip <file> [out.gz]\n");
            else {
                long n = sys_gzip(src, dst);
                if (n < 0) print("gzip: failed (missing or too big)\n");
                else { char nb[12]; itoa_simple((int)n, nb); print("gzip: wrote "); print(dst); print(" ("); print(nb); print(" bytes)\n"); }
            }
        } else if (startswith(line, "gunzip ")) {
            char src[64]; int i = 0; char *p = line + 7;
            while (*p == ' ') p++;
            while (*p && *p != ' ' && i < 63) src[i++] = *p++;
            src[i] = 0; sh_unprot_buf(src);
            while (*p == ' ') p++;
            char dst[64]; int j = 0;
            if (*p) { while (*p && *p != ' ' && j < 63) dst[j++] = *p++; dst[j] = 0; sh_unprot_buf(dst); }
            else {
                int L = 0; while (src[L]) L++;
                if (L > 3 && src[L-3]=='.' && (src[L-2]=='g'||src[L-2]=='G') && (src[L-1]=='z'||src[L-1]=='Z')) {
                    for (int k = 0; k < L-3; k++) dst[k] = src[k]; dst[L-3] = 0;
                } else { dst[0]='O'; dst[1]='U'; dst[2]='T'; dst[3]=0; }
            }
            if (src[0] == 0) print("usage: gunzip <file.gz> [out]\n");
            else {
                long n = sys_gunzip(src, dst);
                if (n < 0) print("gunzip: failed (not a .gz, too big, or missing)\n");
                else { char nb[12]; itoa_simple((int)n, nb); print("gunzip: wrote "); print(dst); print(" ("); print(nb); print(" bytes)\n"); }
            }
        } else if ((startswith(line, "cp ") || startswith(line, "mv ")) && nargs(line + 3) > 2) {
            int move = (line[0] == 'm');
            char tbuf[256]; int tn = 0; char *av[16]; int ac = 0;
            const char *q = line + 3;
            while (*q && ac < 16) {
                while (*q == ' ') q++;
                if (!*q) break;
                if (tn >= 255) break;
                av[ac++] = tbuf + tn;
                while (*q && *q != ' ' && tn < 255) tbuf[tn++] = *q++;
                tbuf[tn++] = 0;
            }
            for (int i = 0; i < ac; i++) sh_unprot_buf(av[i]);
            const char *dest = av[ac - 1];
            int destdir = 0;
            if (sys_chdir(dest) >= 0) { destdir = 1; sys_chdir(cwd); }
            if (!destdir) { print(move?"mv":"cp"); print(": target is not a directory: "); print(dest); print("\n"); g_status = 1; }
            else for (int s = 0; s < ac - 1; s++) {
                const char *srcf = av[s];
                long n; char *buf = slurp(srcf, &n);
                if (!buf) { print(move?"mv":"cp"); print(": no such file: "); print(srcf); print("\n"); continue; }
                const char *base = srcf; for (const char *t = srcf; *t; t++) if (*t == '/') base = t + 1;
                char dpath[160]; int d = 0; for (const char *t = dest; *t && d < 158; t++) dpath[d++] = *t;
                if (d > 0 && dpath[d-1] != '/' && d < 158) dpath[d++] = '/';
                for (const char *t = base; *t && d < 159; t++) dpath[d++] = *t;
                dpath[d] = 0;
                if (sys_writefile(dpath, buf, (unsigned long)n) < 0) { print(move?"mv":"cp"); print(": write failed: "); print(dpath); print("\n"); g_status = 1; }
                else { if (move) sys_delete(srcf); print(move?"moved ":"copied "); print(srcf); print(" -> "); print(dpath); print("\n"); }
                free(buf);
            }
        } else if (startswith(line, "cp ") || startswith(line, "mv ")) {
            int move = (line[0] == 'm');
            char src[64]; int i = 0; char *p = line + 3;
            while (*p == ' ') p++;
            while (*p && *p != ' ' && i < 63) src[i++] = *p++;
            src[i] = 0; sh_unprot_buf(src);
            while (*p == ' ') p++;
            sh_unprot_buf(p);
            if (src[0] == 0 || *p == 0) { print("usage: "); print(move?"mv":"cp"); print(" <src> <dst>\n"); }
            else if (sys_chdir(src) >= 0) {
                sys_chdir(cwd);
                char dst[128]; { int d = 0; for (const char *s = p; *s && d < 127; s++) dst[d++] = *s; dst[d] = 0; }
                if (move && !streq(src, dst) && sys_rename(src, dst) >= 0)
                    { print("moved "); print(src); print(" -> "); print(dst); print("\n"); }
                else { print(move ? "mv" : "cp"); print(": "); print(src); print(" is a directory (cp/mv -r unsupported; rename only within an ext2 mount)\n"); g_status = 1; }
            }
            else {
                unsigned long cap = 65536;
                char *buf = malloc(cap);
                long n = buf ? sys_readfile(src, buf, cap) : -1;
                while (buf && n == (long)cap && cap < (32UL << 20)) {
                    cap <<= 1; free(buf); buf = malloc(cap);
                    if (buf) n = sys_readfile(src, buf, cap);
                }
                if (!buf)                print("cp/mv: file too large (out of memory)\n");
                else if (n < 0)          print("no such file\n");
                else if (n == (long)cap) print("cp/mv: file too large to copy\n");
                else {
                    char dst[128]; int isdir = 0;
                    if (sys_chdir(p) >= 0) { isdir = 1; sys_chdir(cwd); }
                    if (isdir) {
                        const char *base = src; for (const char *s = src; *s; s++) if (*s == '/') base = s + 1;
                        int d = 0; for (const char *s = p; *s && d < 126; s++) dst[d++] = *s;
                        if (d > 0 && dst[d-1] != '/' && d < 126) dst[d++] = '/';
                        for (const char *s = base; *s && d < 127; s++) dst[d++] = *s;
                        dst[d] = 0;
                    } else { int d = 0; for (const char *s = p; *s && d < 127; s++) dst[d++] = *s; dst[d] = 0; }
                    if (move && !streq(src, dst) && sys_rename(src, dst) >= 0) {
                        print("moved "); print(src); print(" -> "); print(dst); print("\n");
                    } else if (sys_writefile(dst, buf, (unsigned long)n) < 0) print("write failed\n");
                    else {
                        if (move && !streq(src, dst)) sys_delete(src);
                        print(move ? "moved " : "copied "); print(src);
                        print(" -> "); print(dst); print("\n");
                    }
                }
                free(buf);
            }
        } else if (startswith(line, "rm ")) {
            const char *p = line + 3; int any = 0, force = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[64]; int j = 0;
                while (*p && *p != ' ' && j < 63) name[j++] = *p++;
                name[j] = 0; sh_unprot_buf(name);
                if (streq(name, "-f")) { force = 1; continue; }
                any = 1;
                if (sys_delete(name) < 0) { if (!force) { perr("rm: no such file, or dir not empty: "); print(name); print("\n"); g_status = 1; } }
                else { print("removed "); print(name); print("\n"); }
            }
            if (!any && !force) print("usage: rm <file>...\n");
        } else if (startswith(line, "touch ")) {
            const char *p = line + 6; int any = 0;
            while (*p) {
                while (*p == ' ') p++;
                if (!*p) break;
                char name[64]; int j = 0;
                while (*p && *p != ' ' && j < 63) name[j++] = *p++;
                name[j] = 0; sh_unprot_buf(name); any = 1;
                char probe[1];
                if (sys_readfile(name, probe, 1) >= 0) { }
                else if (sys_writefile(name, "", 0) < 0) { print("touch: failed: "); print(name); print("\n"); g_status = 1; }
                else { print("created "); print(name); print("\n"); }
            }
            if (!any) print("usage: touch <file>...\n");
        } else if (startswith(line, "edit ")) {
            char fname[32]; int i = 0;
            for (char *q = line + 5; *q && i < 31; q++) fname[i++] = *q;
            fname[i] = 0; sh_unprot_buf(fname);
            sys_setcolor(8); print("-- editor: type lines, '.' on its own line to save --\n"); sys_setcolor(0);
            char doc[1024], l[128]; int dl = 0;
            for (;;) {
                sys_setcolor(4); print("> "); sys_setcolor(0);
                int n = readline(l, sizeof(l));
                if (n == 1 && l[0] == '.') break;
                for (int k = 0; l[k] && dl < 1023; k++) doc[dl++] = l[k];
                if (dl < 1023) doc[dl++] = '\n';
            }
            if (sys_writefile(fname, doc, dl) < 0) { sys_setcolor(2); print("edit: write failed\n"); sys_setcolor(0); }
            else { sys_setcolor(9); print("saved "); print(fname); sys_setcolor(0); print("\n"); }
        } else if (startswith(line, "hexedit ")) {
            const char *p = line + 8; while (*p == ' ') p++;
            char fn[64]; int i = 0; while (*p && *p != ' ' && i < 63) fn[i++] = *p++; fn[i] = 0; sh_unprot_buf(fn);
            if (!fn[0]) { print("usage: hexedit <file>\n"); g_status = 2; }
            else if (sys_spawn_arg("hexedit", fn) < 0) { print("hexedit: launch failed\n"); g_status = 1; }
            else { print("launched hexedit on "); print(fn); print("\n"); }
        } else if (startswith(line, "write ")) {
            char *p = line + 6, fname[32]; int i = 0;
            while (*p && *p != ' ' && i < 31) fname[i++] = *p++;
            fname[i] = 0; sh_unprot_buf(fname);
            if (*p == ' ') p++;
            sh_unprot_buf(p);
            long n = sys_writefile(fname, p, ustrlen(p));
            if (n < 0) print("write: failed\n");
            else { print("wrote "); print(fname); print("\n"); }
        } else if (streq(line, "return") || startswith(line, "return ")) {
            const char *a = line + 6; while (*a == ' ') a++;
            if (*a) g_status = (int)sh_str2long(a);
            g_returning = 1;
        } else if (streq(line, "break") || streq(line, "continue")) {
            if (g_loopdepth > 0) g_loopbrk = (line[0] == 'b') ? 1 : 2;
            g_status = 0;
        } else if (line[0] == '(' && line[1] == '(') {
            char ex[256]; int el = 0; const char *q = line + 2;
            while (*q && el < 255) ex[el++] = *q++;
            while (el > 0 && ex[el-1] == ' ') el--;
            if (el >= 2 && ex[el-1] == ')' && ex[el-2] == ')') el -= 2;
            ex[el] = 0;
            long v = sh_do_assign(ex);
            g_status = v ? 0 : 1;
        } else if (streq(line, "exit")) {
            print("bye!\n");
            return 1;
        } else {
            const char *p = line;
            char prog[64]; int pi = 0; while (*p && *p != ' ' && pi < 63) prog[pi++] = *p++; prog[pi] = 0; sh_unprot_buf(prog);
            while (*p == ' ') p++;
            char arg[64]; int ai = 0; while (*p && *p != ' ' && ai < 63) arg[ai++] = *p++; arg[ai] = 0; sh_unprot_buf(arg);
            long rc = arg[0] ? sys_spawn_arg(prog, arg) : sys_spawn(prog);
            if (rc < 0) rc = sh_run_linux_fg(line, prog);
            if (rc < 0) {
                sys_setcolor(2); print("unknown command: ");
                print(line);
                print("  (try 'help')\n"); sys_setcolor(0);
                g_status = 1;
            } else g_status = 0;
        }
    } while (0);
    return 0;
}

static long sh_run_linux_fg(const char *line, const char *prog)
{
    if (!prog[0]) return -1;
    static const char *dirs[] = { "", "/usr/bin/", "/bin/", "/usr/local/bin/", 0 };
    char path[192], probe[208];
    struct statx meta;
    int found = 0;

    for (int d = 0; dirs[d] && !found; d++) {
        if (d == 0 && prog[0] != '/') continue;
        int i = 0;
        for (const char *q = dirs[d]; *q && i < 190; q++) path[i++] = *q;
        for (const char *q = prog;    *q && i < 190; q++) path[i++] = *q;
        path[i] = 0;
        int k = 0;
        for (const char *q = "/disk2"; *q; q++) probe[k++] = *q;
        for (int j = 0; path[j] && k < 206; j++) probe[k++] = path[j];
        probe[k] = 0;
        if (sys_statx(probe, &meta) == 0 && (meta.stx_mode & 0170000u) != 0040000u) found = 1;
    }
    if (!found) return -1;

    const char *rest = line;
    while (*rest && *rest != ' ') rest++;
    while (*rest == ' ') rest++;

    long pid = sys_linux_run(path, rest);
    if (pid < 0) { print("could not start "); print(path); print("\n"); return 1; }
    int status = 0;
    sys_waitpid((int)pid, &status);
    return status;
}

static void write_redirect(const char *file, const char *buf, unsigned long len, int append) {
    if (append) {
        long oldlen; char *old = slurp(file, &oldlen);
        unsigned long ol = (old && oldlen > 0) ? (unsigned long)oldlen : 0;
        char *combined = malloc(ol + len + 1);
        if (combined) {
            for (unsigned long i = 0; i < ol;  i++) combined[i]      = old[i];
            for (unsigned long i = 0; i < len; i++) combined[ol + i] = buf[i];
            sys_writefile(file, combined, ol + len);
            free(combined);
        }
        free(old);
    } else {
        sys_writefile(file, buf, len);
    }
}

static void run_pipe(char *line, char *cwd, const char *rfile, int append) {
    char cmd[160];
    const char *seg = line;
    int first = 1;

    for (;;) {
        const char *bar = seg;
        while (*bar && *bar != '|') bar++;

        const char *s = seg;
        while (*s == ' ') s++;
        const char *e = bar;
        while (e > s && (e[-1] == ' ')) e--;
        int ci = 0;
        while (s < e && ci < 158) cmd[ci++] = *s++;
        cmd[ci] = 0;

        if (!first && ci > 0) {
            const char *suf = " PIPE.TMP";
            for (int i = 0; suf[i] && ci < 159; i++) cmd[ci++] = suf[i];
            cmd[ci] = 0;
        }

        int last = (*bar != '|');

        if (ci == 0) {
        } else if (last) {
            if (rfile) {
                cap_begin();
                run_command(cmd, cwd);
                unsigned long rlen; char *cb = cap_end(&rlen);
                if (cb) { write_redirect(rfile, cb, rlen, append); free(cb); }
            } else {
                run_command(cmd, cwd);
            }
        } else {
            cap_begin();
            run_command(cmd, cwd);
            unsigned long len; char *cb = cap_end(&len);
            if (cb) { sys_writefile("PIPE.TMP", cb, len); free(cb); }
        }

        if (last) break;
        seg = bar + 1;
        first = 0;
    }

    sys_delete("PIPE.TMP");
}

static void glob_expand(const char *src, char *dst, int dstsz){
    static char listing[8192];
    long ln = sys_list(listing, sizeof listing - 1); if (ln < 0) ln = 0; listing[ln] = 0;
    int dp = 0;
    const char *p = src;
    while (*p) {
        while (*p == ' ') p++;
        if (!*p) break;
        const char *ts = p; while (*p && *p != ' ') p++; int tl = (int)(p - ts);
        int isglob = 0; for (int i = 0; i < tl; i++) if (ts[i] == '*' || ts[i] == '?') { isglob = 1; break; }
        int appended = 0;
        if (isglob) {
            char pat[64]; int pl = tl < 63 ? tl : 63; for (int i = 0; i < pl; i++) pat[i] = ts[i]; pat[pl] = 0;
            const char *q = listing;
            while (*q) {
                char name[64]; int ni = 0;
                while (*q && *q != ' ' && *q != '\n' && *q != '\r' && ni < 63) name[ni++] = *q++;
                name[ni] = 0;
                while (*q && *q != '\n') q++; if (*q) q++;
                if (ni && name[ni-1] != '/' && glob_match(pat, name)) {
                    for (int i = 0; i < ni && dp < dstsz - 1; i++) dst[dp++] = name[i];
                    if (dp < dstsz - 1) dst[dp++] = ' ';
                    appended = 1;
                }
            }
        }
        if (!appended) {
            for (int i = 0; i < tl && dp < dstsz - 1; i++) dst[dp++] = ts[i];
            if (dp < dstsz - 1) dst[dp++] = ' ';
        }
    }
    if (dp > 0 && dst[dp-1] == ' ') dp--;
    dst[dp] = 0;
}

static int in_cmdsub;
static int cmdsub_expand(const char *src, char *dst, int dstsz, char *cwd) {
    if (in_cmdsub >= 8) return 0;
    int has = 0;
    for (int i = 0; src[i]; i++) if (src[i]=='$' && src[i+1]=='(' && src[i+2]!='(') { has = 1; break; }
    if (!has) return 0;
    int o = 0;
    for (int i = 0; src[i] && o < dstsz-1; ) {
        if (src[i]=='$' && src[i+1]=='(' && src[i+2]!='(') {
            int depth = 1, j = i + 2, s = j;
            while (src[j] && depth) { if (src[j]=='(') depth++; else if (src[j]==')') { depth--; if (!depth) break; } j++; }
            char inner[1024]; int ii = 0; for (int k = s; k < j && ii < 1023; k++) inner[ii++] = src[k]; inner[ii] = 0;
            in_cmdsub++; cap_begin(); run_input_line(inner, cwd);
            unsigned long clen; char *cb = cap_end(&clen); in_cmdsub--;
            if (cb) {
                while (clen > 0 && cb[clen-1] == '\n') clen--;
                for (unsigned long k = 0; k < clen && o < dstsz-1; k++) dst[o++] = cb[k]=='\n' ? ' ' : cb[k];
                free(cb);
            }
            i = (src[j]==')') ? j + 1 : j;
        } else dst[o++] = src[i++];
    }
    dst[o] = 0;
    return 1;
}

static int run_line(char *line, char *cwd) {
    static char gline[1024], vline[1024], aline[1024], bline[1024], tline[1024];
    static char subline[9][1024];
    int sbi = in_cmdsub < 9 ? in_cmdsub : 8;
    sh_quote_pass(line);
    char *cmd = line;
    if (cmdsub_expand(cmd, subline[sbi], sizeof subline[0], cwd)) cmd = subline[sbi];
    if (expand_vars(cmd, vline, sizeof vline)) cmd = vline;
    { int wl = 0; while (cmd[wl] && cmd[wl] != ' ') wl++;
      const char *av = wl ? alias_get(cmd, wl) : 0;
      if (av) { int o = 0;
          for (int i = 0; av[i] && o < 1023; i++) aline[o++] = av[i];
          for (int i = wl; cmd[i] && o < 1023; i++) aline[o++] = cmd[i];
          aline[o] = 0; cmd = aline; } }
    if (expand_tilde(cmd, tline, sizeof tline)) cmd = tline;
    if (expand_braces(cmd, bline, sizeof bline)) cmd = bline;
    if (cmd[0] == '(' && cmd[1] == '(')
        return run_command(cmd, cwd);
    for (int i = 0; cmd[i]; i++) if (cmd[i] == '*' || cmd[i] == '?') {
        glob_expand(cmd, gline, sizeof gline); cmd = gline; break;
    }

    const char *rfile = 0; int append = 0;
    for (int i = 0; cmd[i]; i++) if (cmd[i] == '>') {
        if (cmd[i+1] == '>') { append = 1; rfile = &cmd[i+2]; } else { rfile = &cmd[i+1]; }
        cmd[i] = 0;
        while (i > 0 && cmd[i-1] == ' ') cmd[--i] = 0;
        while (*rfile == ' ') rfile++;
        char *fe = (char *)rfile; while (*fe) fe++; while (fe > rfile && fe[-1] == ' ') *--fe = 0;
        sh_unprot_buf((char *)rfile);
        if (!*rfile) rfile = 0;
        break;
    }

    for (int i = 0; cmd[i]; i++) if (cmd[i] == '<' && cmd[i+1] == '<' && cmd[i+2] == '<') {
        char *str = &cmd[i+3]; while (*str == ' ') str++;
        char sb[1024]; int sl = 0; while (str[sl] && sl < 1022) { sb[sl] = str[sl]; sl++; } sb[sl] = 0;
        sh_unprot_buf(sb);
        int e2 = 0; while (sb[e2]) e2++; while (e2 > 0 && sb[e2-1] == ' ') sb[--e2] = 0;
        sb[e2++] = '\n';
        sys_writefile("/tmp/HERESTR", sb, (unsigned long)e2);
        cmd[i] = 0;
        while (i > 0 && cmd[i-1] == ' ') cmd[--i] = 0;
        int e = i; if (e < 1008) cmd[e++] = ' ';
        const char *tf = "/tmp/HERESTR"; for (int k = 0; tf[k] && e < 1022; k++) cmd[e++] = tf[k]; cmd[e] = 0;
        break;
    }

    for (int i = 0; cmd[i]; i++) if (cmd[i] == '<') {
        char *infile = &cmd[i+1]; while (*infile == ' ') infile++;
        char fcopy[160]; int fc = 0; while (infile[fc] && infile[fc] != ' ' && fc < 159) { fcopy[fc] = infile[fc]; fc++; } fcopy[fc] = 0;
        cmd[i] = 0;
        while (i > 0 && cmd[i-1] == ' ') cmd[--i] = 0;
        if (fcopy[0]) { int e = i; if (e < 1022) cmd[e++] = ' '; for (int k = 0; fcopy[k] && e < 1022; k++) cmd[e++] = fcopy[k]; cmd[e] = 0; }
        break;
    }

    if (g_xtrace && *cmd) {
        char tr[256]; int ti = 0; for (int k = 0; cmd[k] && ti < 255; k++) tr[ti++] = cmd[k]; tr[ti] = 0;
        sh_unprot_buf(tr);
        print("+ "); print(tr); print("\n");
    }
    int piped = 0;
    for (int i = 0; cmd[i]; i++) if (cmd[i] == '|') { piped = 1; break; }

    if (piped) { run_pipe(cmd, cwd, rfile, append); return 0; }
    if (rfile) {
        cap_begin();
        run_command(cmd, cwd);
        unsigned long rlen; char *cb = cap_end(&rlen);
        if (cb) { write_redirect(rfile, cb, rlen, append); free(cb); }
        return 0;
    }
    return run_command(cmd, cwd);
}

static int run_andor(char *seg, char *cwd) {
    char *p = seg;
    int run_this = 1, exitflag = 0, skipped = 0;
    while (p) {
        char *op = p; int oplen = 0, pd = 0, q = 0;
        while (*op) {
            if (q) { if (*op == q) q = 0; op++; continue; }
            if (*op == '"' || *op == '\'') { q = *op; op++; continue; }
            if (op[0] == '$' && op[1] == '(') { pd++; op += 2; continue; }
            if (pd > 0) { if (*op == '(') pd++; else if (*op == ')') pd--; op++; continue; }
            if ((op[0] == '&' && op[1] == '&') || (op[0] == '|' && op[1] == '|')) { oplen = 2; break; }
            op++;
        }
        char opc = oplen ? op[0] : 0;
        if (oplen) *op = 0;
        while (*p == ' ') p++;
        char *e = p; while (*e) e++;
        while (e > p && e[-1] == ' ') *--e = 0;
        if (run_this && *p) { if (run_line(p, cwd)) exitflag = 1; }
        else if (*p) skipped = 1;
        if      (opc == '&') run_this = (g_status == 0);
        else if (opc == '|') run_this = (g_status != 0);
        p = oplen ? op + oplen : 0;
    }
    if (g_errexit && !g_cond_depth && !in_cmdsub && !skipped && g_status != 0) g_errexit_tripped = 1;
    return exitflag;
}

static long sh_do_assign(const char *e) {
    while (*e == ' ') e++;
    const char *vs = e; int vl = 0; while (sh_vchar(e[vl])) vl++;
    if (vl == 0) { const char *q = e; return *q ? sh_eval(&q) : 0; }
    const char *op = e + vl; while (*op == ' ') op++;
    char num[24];
    if (op[0]=='+' && op[1]=='+') { long o=sh_var(vs,vl); ltoa_simple(o+1, num); vset(vs,vl,num); return o; }
    if (op[0]=='-' && op[1]=='-') { long o=sh_var(vs,vl); ltoa_simple(o-1, num); vset(vs,vl,num); return o; }
    if (op[0]=='=' && op[1]!='=') { const char *q=op+1; long r=sh_eval(&q); ltoa_simple(r,num); vset(vs,vl,num); return r; }
    if (op[1]=='=' && (op[0]=='+'||op[0]=='-'||op[0]=='*'||op[0]=='/'||op[0]=='%')) {
        const char *q=op+2; long r=sh_eval(&q), cur=sh_var(vs,vl), nv;
        switch(op[0]){ case '+':nv=cur+r;break; case '-':nv=cur-r;break; case '*':nv=cur*r;break; case '/':nv=r?cur/r:0;break; default:nv=r?cur%r:0; }
        ltoa_simple(nv,num); vset(vs,vl,num); return nv;
    }
    { const char *q=e; return sh_eval(&q); }
}
static int run_for_carith(char *p, char *cwd) {
    char *close = 0; int depth = 0;
    for (char *q = p + 2; *q; q++) {
        if (*q == '(') depth++;
        else if (*q == ')') { if (depth > 0) depth--; else if (q[1] == ')') { close = q; break; } }
    }
    if (!close) { print("for: missing '))'\n"); g_status=1; return 0; }
    *close = 0;
    char *init = p + 2, *cond, *incr, *s1 = init, *s2;
    while (*s1 && *s1 != ';') s1++;
    if (*s1 != ';') { print("for: ((init; cond; incr))\n"); g_status=1; return 0; }
    *s1 = 0; cond = s1 + 1; s2 = cond;
    while (*s2 && *s2 != ';') s2++;
    if (*s2 != ';') { print("for: ((init; cond; incr))\n"); g_status=1; return 0; }
    *s2 = 0; incr = s2 + 1;
    char *a = close + 2; while (*a == ' ') a++; if (*a == ';') a++; while (*a == ' ') a++;
    if (!(a[0]=='d' && a[1]=='o' && (a[2]==' '||a[2]==0))) { print("for: missing 'do'\n"); g_status=1; return 0; }
    char *body = a + 2; while (*body == ' ') body++;
    int blen = (int)ustrlen(body); while (blen>0 && body[blen-1]==' ') body[--blen]=0;
    if (!(blen >= 4 && streq(body+blen-4, "done"))) { print("for: missing 'done'\n"); g_status=1; return 0; }
    blen -= 4; while (blen>0 && body[blen-1]==' ') blen--; if (blen>0 && body[blen-1]==';') blen--; while (blen>0 && body[blen-1]==' ') blen--;
    body[blen] = 0;
    sh_do_assign(init);
    int doexit = 0, iters = 0; char bodybuf[1024];
    g_loopdepth++;
    while (!doexit) {
        if (iters++ >= 100000) { print("\nfor: stopped at 100000 iterations\n"); break; }
        int k = sys_pollkey(); if (k == 0x83 || k == 27) { print("\n^C\n"); break; }
        { const char *q = cond; while (*q == ' ') q++; long cv = *q ? sh_eval(&q) : 1; if (!cv) break; }
        int bi = 0; for (const char *c = body; *c && bi < 1023; c++) bodybuf[bi++] = *c; bodybuf[bi] = 0;
        if (run_input_line(bodybuf, cwd)) doexit = 1;
        if (g_returning || g_errexit_tripped) break;
        if (g_loopbrk) { int brk = (g_loopbrk == 1); g_loopbrk = 0; if (brk) break; }
        sh_do_assign(incr);
    }
    g_loopdepth--;
    return doexit;
}
static int run_for(char *line, char *cwd) {
    char *p = line + 3; while (*p == ' ') p++;
    if (p[0] == '(' && p[1] == '(') return run_for_carith(p, cwd);
    char var[32]; int vi = 0;
    while (*p && *p != ' ' && vi < 31) var[vi++] = *p++;
    var[vi] = 0;
    while (*p == ' ') p++;
    if (!(p[0]=='i' && p[1]=='n' && (p[2]==' '||p[2]==0))) { print("for: syntax: for V in WORDS; do CMDS; done\n"); g_status=1; return 0; }
    p += 2; while (*p == ' ') p++;
    char *list = p, *semi = p; while (*semi && *semi != ';') semi++;
    if (*semi != ';') { print("for: missing ';' before do\n"); g_status=1; return 0; }
    *semi = 0;
    char *q = semi + 1; while (*q == ' ') q++;
    if (!(q[0]=='d' && q[1]=='o' && (q[2]==' '||q[2]==0))) { print("for: missing 'do'\n"); g_status=1; return 0; }
    q += 2; while (*q == ' ') q++;
    char *body = q;
    int blen = (int)ustrlen(body);
    while (blen > 0 && body[blen-1]==' ') body[--blen]=0;
    if (!(blen >= 4 && streq(body+blen-4, "done"))) { print("for: missing 'done'\n"); g_status=1; return 0; }
    blen -= 4; while (blen>0 && body[blen-1]==' ') blen--;
    if (blen>0 && body[blen-1]==';') blen--;
    while (blen>0 && body[blen-1]==' ') blen--;
    body[blen] = 0;
    char elist[1024], glist[1024], bodybuf[1024], sublist[1024], blist[1024];
    char *lst = list;
    if (cmdsub_expand(lst, sublist, sizeof sublist, cwd)) lst = sublist;
    if (expand_vars(lst, elist, sizeof elist)) lst = elist;
    if (expand_braces(lst, blist, sizeof blist)) lst = blist;
    for (int i=0; lst[i]; i++) if (lst[i]=='*' || lst[i]=='?') { glob_expand(lst, glist, sizeof glist); lst = glist; break; }
    int doexit = 0;
    char *w = lst;
    g_loopdepth++;
    while (*w && !doexit) {
        while (*w == ' ') w++;
        if (!*w) break;
        char *we = w; while (*we && *we != ' ') we++;
        char wsave = *we; *we = 0;
        sh_unprot_buf(w);
        vset(var, vi, w);
        *we = wsave;
        int bi = 0; for (const char *b = body; *b && bi < 1023; b++) bodybuf[bi++] = *b; bodybuf[bi] = 0;
        if (run_input_line(bodybuf, cwd)) doexit = 1;
        if (g_returning || g_errexit_tripped) break;
        if (g_loopbrk) { int brk = (g_loopbrk == 1); g_loopbrk = 0; if (brk) break; }
        w = we;
    }
    g_loopdepth--;
    return doexit;
}

static char *sh_substr(char *h, const char *n) {
    for (; *h; h++) { int i = 0; while (n[i] && h[i] == n[i]) i++; if (!n[i]) return h; }
    return 0;
}

static int run_if(char *line, char *cwd) {
    char *p = line + 2; while (*p == ' ') p++;
    char *thn = sh_substr(p, "; then");
    if (!thn) { print("if: missing '; then'\n"); g_status = 1; return 0; }
    *thn = 0;
    char *body = thn + 6; while (*body == ' ') body++;
    int blen = (int)ustrlen(body);
    while (blen > 0 && body[blen-1] == ' ') body[--blen] = 0;
    if (!(blen >= 2 && streq(body+blen-2, "fi"))) { print("if: missing 'fi'\n"); g_status = 1; return 0; }
    blen -= 2; while (blen>0 && body[blen-1]==' ') blen--;
    if (blen>0 && body[blen-1]==';') blen--;
    while (blen>0 && body[blen-1]==' ') blen--;
    body[blen] = 0;
    char *thenb = body, *elseb = 0;
    char elsebuf[1024];
    char *eif = sh_substr(body, "; elif ");
    if (eif) {
        *eif = 0;
        const char *rest = eif + 7;
        int bi = 0; const char *pre = "if ";
        while (*pre) elsebuf[bi++] = *pre++;
        while (*rest && bi < 1019) elsebuf[bi++] = *rest++;
        const char *suf = "; fi"; while (*suf && bi < 1023) elsebuf[bi++] = *suf++;
        elsebuf[bi] = 0; elseb = elsebuf;
    } else {
        char *els = sh_substr(body, "; else");
        if (els) { *els = 0; elseb = els + 6; while (*elseb == ' ') elseb++; }
    }
    g_cond_depth++; run_input_line(p, cwd); g_cond_depth--;
    if (g_status == 0) return run_input_line(thenb, cwd);
    if (elseb)         return run_input_line(elseb, cwd);
    return 0;
}

static int run_case(char *line, char *cwd) {
    char *p = line + 4; while (*p == ' ') p++;
    char *inkw = sh_substr(p, " in ");
    if (!inkw) { print("case: missing 'in'\n"); g_status = 1; return 0; }
    *inkw = 0;
    char wordbuf[256]; char *word = p;
    if (expand_vars(p, wordbuf, sizeof wordbuf)) word = wordbuf;
    while (*word == ' ') word++;
    { int wl = (int)ustrlen(word); while (wl > 0 && word[wl-1] == ' ') word[--wl] = 0; }
    char *body = inkw + 4; while (*body == ' ') body++;
    int blen = (int)ustrlen(body);
    while (blen > 0 && body[blen-1] == ' ') body[--blen] = 0;
    if (!(blen >= 4 && streq(body + blen - 4, "esac"))) { print("case: missing 'esac'\n"); g_status = 1; return 0; }
    blen -= 4; while (blen > 0 && body[blen-1] == ' ') blen--;
    body[blen] = 0;
    g_status = 0;
    char *arm = body;
    while (arm && *arm) {
        char *sep = sh_substr(arm, ";;"); char *next = 0;
        if (sep) { *sep = 0; next = sep + 2; }
        while (*arm == ' ' || *arm == ';') arm++;
        char *rp = arm; while (*rp && *rp != ')') rp++;
        if (*rp == ')') {
            *rp = 0; char *cmds = rp + 1;
            int hit = 0; char *pat = arm;
            while (pat && !hit) {
                char *bar = pat; while (*bar && *bar != '|') bar++;
                char psave = *bar; if (*bar) *bar = 0;
                char *pp = pat; while (*pp == ' ') pp++;
                { int pl = (int)ustrlen(pp); while (pl > 0 && pp[pl-1] == ' ') pp[--pl] = 0; }
                if (glob_match(pp, word)) hit = 1;
                if (psave) *bar = psave;
                pat = psave ? bar + 1 : 0;
            }
            if (hit) { run_input_line(cmds, cwd); return 0; }
        }
        arm = next;
    }
    return 0;
}

static int run_while_until(char *line, char *cwd, int invert) {
    const char *kw = invert ? "until" : "while";
    char *p = line + 5; while (*p == ' ') p++;
    char *cond = p, *semi = p; while (*semi && *semi != ';') semi++;
    if (*semi != ';') { print(kw); print(": missing ';' before do\n"); g_status = 1; return 0; }
    *semi = 0;
    char *q = semi + 1; while (*q == ' ') q++;
    if (!(q[0]=='d' && q[1]=='o' && (q[2]==' '||q[2]==0))) { print(kw); print(": missing 'do'\n"); g_status = 1; return 0; }
    q += 2; while (*q == ' ') q++;
    char *body = q;
    int blen = (int)ustrlen(body);
    while (blen > 0 && body[blen-1]==' ') body[--blen]=0;
    char readfile[160]; int has_readfile = 0; readfile[0] = 0;
    if (!(blen >= 4 && streq(body+blen-4, "done"))) {
        char *lt = 0; for (int k = 0; k < blen; k++) if (body[k] == '<') lt = body + k;
        if (lt) {
            const char *fp = lt + 1; while (*fp == ' ') fp++;
            int fi = 0; while (*fp && fi < 159) readfile[fi++] = SH_UNPROT(*fp++);
            while (fi > 0 && readfile[fi-1] == ' ') fi--; readfile[fi] = 0;
            char *be = lt; while (be > body && be[-1] == ' ') be--; *be = 0; blen = (int)(be - body);
            if (blen >= 4 && streq(body+blen-4, "done") && readfile[0]) has_readfile = 1;
        }
    }
    if (!(blen >= 4 && streq(body+blen-4, "done"))) { print(kw); print(": missing 'done'\n"); g_status = 1; return 0; }
    blen -= 4; while (blen>0 && body[blen-1]==' ') blen--;
    if (blen>0 && body[blen-1]==';') blen--;
    while (blen>0 && body[blen-1]==' ') blen--;
    body[blen] = 0;
    int doexit = 0, iters = 0;
    char condbuf[1024], bodybuf[1024];
    char *rd_save_src = g_read_src; long rd_save_pos = g_read_pos, rd_save_len = g_read_len; int rd_save_reading = g_reading;
    char *rdbuf = 0;
    if (has_readfile) {
        long rn; rdbuf = slurp(readfile, &rn);
        if (rdbuf) { g_read_src = rdbuf; g_read_pos = 0; g_read_len = rn; g_reading = 1; }
        else { print(kw); print(": no such file: "); print(readfile); print("\n"); g_read_src = 0; g_read_pos = 0; g_read_len = 0; g_reading = 1; }
    }
    g_loopdepth++;
    while (!doexit) {
        if (iters >= 100000) { print("\n"); print(kw); print(": stopped at 100000 iterations\n"); break; }
        int k = sys_pollkey(); if (k == 0x83 || k == 27) { print("\n^C\n"); break; }
        int ci = 0; for (const char *c = cond; *c && ci < 1023; c++) condbuf[ci++] = *c; condbuf[ci] = 0;
        g_cond_depth++; run_input_line(condbuf, cwd); g_cond_depth--;
        if (invert ? (g_status == 0) : (g_status != 0)) break;
        int bi = 0; for (const char *c = body; *c && bi < 1023; c++) bodybuf[bi++] = *c; bodybuf[bi] = 0;
        if (run_input_line(bodybuf, cwd)) doexit = 1;
        if (g_returning || g_errexit_tripped) break;
        if (g_loopbrk) { int brk = (g_loopbrk == 1); g_loopbrk = 0; if (brk) break; }
        iters++;
    }
    g_loopdepth--;
    if (has_readfile) { free(rdbuf); g_read_src = rd_save_src; g_read_pos = rd_save_pos; g_read_len = rd_save_len; g_reading = rd_save_reading; }
    return doexit;
}
static int run_while(char *line, char *cwd) { return run_while_until(line, cwd, 0); }
static int run_until(char *line, char *cwd) { return run_while_until(line, cwd, 1); }

static int run_input_line(char *line, char *cwd) {
    char *t = line; while (*t == ' ') t++;
    if (startswith(t, "js -e ")) { run_js(t + 6); g_status = 0; return 0; }
    { const char *q = t; while (*q && *q != ' ' && *q != '(') q++;
      if (q > t && *q == '(' && q[1] == ')') {
          const char *b = q + 2; while (*b == ' ') b++;
          if (*b == '{') {
              const char *body = b + 1; while (*body == ' ') body++;
              int depth = 1; const char *close = 0;
              for (const char *e = body; *e; e++) {
                  if (*e == '{') depth++;
                  else if (*e == '}' && --depth == 0) { close = e; break; }
              }
              if (close) {
                  char bb[256]; int bi = 0; for (const char *c = body; c < close && bi < 255; c++) bb[bi++] = *c;
                  while (bi > 0 && (bb[bi-1] == ' ' || bb[bi-1] == ';')) bi--;
                  bb[bi] = 0;
                  func_set(t, (int)(q - t), bb); g_status = 0;
                  const char *rest = close + 1;
                  while (*rest == ' ' || *rest == ';') rest++;
                  if (*rest) return run_input_line((char *)rest, cwd);
                  return 0;
              }
          }
      } }
    sh_quote_pass(line);
    char *seg = line; int doexit = 0;
    while (seg && !doexit) {
        char *semi = seg + sh_next_sep(seg);
        int more = (*semi == ';'); if (more) *semi = 0;
        while (*seg == ' ') seg++;
        if (*seg) {
            int rc;
            if (startswith(seg, "for "))        rc = run_for(seg, cwd);
            else if (startswith(seg, "while ")) rc = run_while(seg, cwd);
            else if (startswith(seg, "until ")) rc = run_until(seg, cwd);
            else if (startswith(seg, "if "))    rc = run_if(seg, cwd);
            else if (startswith(seg, "case "))  rc = run_case(seg, cwd);
            else                                rc = run_andor(seg, cwd);
            if (rc) doexit = 1;
        }
        if (g_returning || g_loopbrk || g_errexit_tripped) break;
        seg = more ? semi + 1 : 0;
    }
    return doexit;
}

static int sh_heredoc_op(const char *s) {
    char q = 0; int paren = 0;
    for (int i = 0; s[i]; i++) {
        char c = s[i];
        if (q) { if (c == q) q = 0; continue; }
        if (c == '"' || c == '\'') { q = c; continue; }
        if (c == '(') { paren++; continue; }
        if (c == ')') { if (paren > 0) paren--; continue; }
        if (paren > 0) continue;
        if (c == '<' && s[i+1] == '<') {
            if (s[i+2] == '<') { i += 2; continue; }
            return i;
        }
    }
    return -1;
}
static char *sh_run_heredoc(char *t, int hd, char *body, char *cwd) {
    int dash = (t[hd + 2] == '-');
    const char *d = t + hd + 2 + dash; while (*d == ' ' || *d == '\t') d++;
    int expand = 1; char q = 0;
    if (*d == '"' || *d == '\'') { q = *d; expand = 0; d++; }
    char delim[64]; int dl = 0;
    while (*d && dl < 63 && (q ? *d != q : (*d != ' ' && *d != '\t'))) delim[dl++] = *d++;
    delim[dl] = 0;
    if (q && *d == q) d++;
    while (*d == ' ' || *d == '\t') d++;
    const char *suffix = d;
    unsigned long cap = 1024, blen = 0; char *bbuf = malloc(cap);
    if (!bbuf) return body;
    char *ln = body;
    while (ln && *ln) {
        char *nl = ln; while (*nl && *nl != '\n') nl++;
        int more = (*nl == '\n'); if (more) *nl = 0;
        char *cmp = ln; if (dash) while (*cmp == '\t') cmp++;
        if (streq(cmp, delim)) { ln = more ? nl + 1 : 0; break; }
        char *bl = ln; if (dash) while (*bl == '\t') bl++;
        char exp[1024]; const char *out = bl;
        if (expand && expand_vars(bl, exp, sizeof exp)) out = exp;
        unsigned long olen = 0; while (out[olen]) olen++;
        if (blen + olen + 2 >= cap) { cap = (blen + olen + 2) * 2; char *nb = realloc(bbuf, cap); if (!nb) break; bbuf = nb; }
        for (unsigned long k = 0; k < olen; k++) bbuf[blen++] = out[k];
        bbuf[blen++] = '\n';
        ln = more ? nl + 1 : 0;
    }
    bbuf[blen] = 0;
    sys_writefile("/tmp/HEREDOC", bbuf, blen);
    free(bbuf);
    char rw[1024]; int p = 0;
    for (int k = 0; k < hd && p < 1000; k++) rw[p++] = t[k];
    while (p > 0 && rw[p - 1] == ' ') p--;
    const char *ins = " /tmp/HEREDOC "; for (int k = 0; ins[k] && p < 1010; k++) rw[p++] = ins[k];
    for (int k = 0; suffix[k] && p < 1022; k++) rw[p++] = suffix[k];
    rw[p] = 0;
    run_input_line(rw, cwd);
    return ln;
}
static void source_file(const char *fn, char *cwd, int silent) {
    if (source_depth >= 8) { if (!silent) print("source: nested too deep\n"); g_status = 1; return; }
    long n; char *txt = slurp(fn, &n);
    if (!txt) { if (!silent) { perr("source: no such file: "); print(fn); print("\n"); g_status = 1; } return; }
    source_depth++;
    char *ln = txt;
    while (ln && *ln) {
        char *nl = ln; while (*nl && *nl != '\n') nl++;
        int more = (*nl == '\n'); if (more) *nl = 0;
        char *t = ln; while (*t == ' ' || *t == '\t') t++;
        int hd = (*t && *t != '#') ? sh_heredoc_op(t) : -1;
        if (hd >= 0) {
            ln = sh_run_heredoc(t, hd, more ? nl + 1 : 0, cwd);
        } else {
            if (*t && *t != '#') run_input_line(t, cwd);
            ln = more ? nl + 1 : 0;
        }
        if (g_returning || g_errexit_tripped) break;
    }
    g_returning = 0; g_loopbrk = 0; g_errexit_tripped = 0;
    source_depth--;
    free(txt);
}

int main(void) {
    print("\n");
    sys_setcolor(4); print("  OS-DEV shell v0.1"); sys_setcolor(8); print(" - running in userspace (ring 3)\n");
    sys_setcolor(8); print("  type "); sys_setcolor(3); print("'help'"); sys_setcolor(8); print(" for commands\n\n"); sys_setcolor(0);

    char line[1024];
    char cwd[128]; cwd[0] = '/'; cwd[1] = 0;
    char lastcmd[1024]; lastcmd[0] = 0;
    source_file(".SHRC", cwd, 1); g_status = 0;
    for (;;) {
        char hn[64]; if (sys_gethostname(hn, sizeof hn) != 0 || !hn[0]) scpy(hn, "osdev");
        sys_setcolor(4); print(hn); sys_setcolor(8); print(":");
        sys_setcolor(6); print(cwd); sys_setcolor(0); print("$ ");
        readline(line, sizeof(line));

        if (line[0] == '!' && line[1] == '!') {
            if (!lastcmd[0]) { print("!!: no previous command\n"); continue; }
            char exp[1024]; int p = 0;
            for (int i = 0; lastcmd[i] && p < 1023; i++) exp[p++] = lastcmd[i];
            for (int i = 2; line[i] && p < 1023; i++) exp[p++] = line[i];
            exp[p] = 0;
            int i = 0; for (; exp[i] && i < 1023; i++) line[i] = exp[i]; line[i] = 0;
            print(line); print("\n");
        }
        { int ne = 0; for (int i = 0; line[i]; i++) if (line[i] != ' ') { ne = 1; break; }
          if (ne) { int i = 0; for (; line[i] && i < 1023; i++) lastcmd[i] = line[i]; lastcmd[i] = 0; } }

        if (run_input_line(line, cwd)) break;
        g_returning = 0; g_loopbrk = 0; g_errexit_tripped = 0;
    }
    return 0;
}
