#include "image.h"
#include "bmp.h"
#include "gif.h"
#include "jpeg.h"
#include "kheap.h"
#include "png.h"
#include "string.h"
#include "svg.h"
#include "webp.h"

uint8_t *decode_image(const uint8_t *data, int len, int *ow, int *oh) {
    if (len >= 16 && data[0]=='R'&&data[1]=='I'&&data[2]=='F'&&data[3]=='F' &&
        data[8]=='W'&&data[9]=='E'&&data[10]=='B'&&data[11]=='P') {
        int w, h; long need;
        if (webp_probe(data, len, &w, &h, &need) != 0) return 0;
        if (w <= 0 || h <= 0 || w > 2048 || h > 2048 || (long)w * h > 1024*1024) return 0;
        if (need <= 0 || need > 32*1024*1024) return 0;
        long rgba_sz = (long)w * h * 4;
        uint8_t *rgba = kmalloc((unsigned long)rgba_sz);
        uint8_t *scr  = kmalloc((unsigned long)need);
        if (!rgba || !scr) { if (rgba) kfree(rgba); if (scr) kfree(scr); return 0; }
        int r = webp_decode(data, len, rgba, (int)rgba_sz, scr, (int)need, ow, oh);
        kfree(scr);
        if (r != 0) { kfree(rgba); return 0; }
        return rgba;
    }
    if (len >= 4 && data[0]==0xFF && data[1]==0xD8 && data[2]==0xFF) {
        int w, h; long need;
        if (jpeg_probe(data, len, &w, &h, &need) != 0) return 0;
        if (w <= 0 || h <= 0 || w > 2048 || h > 2048 || (long)w * h > 1024*1024) return 0;
        if (need <= 0 || need > 8*1024*1024) return 0;
        long rgba_sz = (long)w * h * 4;
        uint8_t *rgba = kmalloc((unsigned long)rgba_sz);
        uint8_t *scr  = kmalloc((unsigned long)need);
        if (!rgba || !scr) { if (rgba) kfree(rgba); if (scr) kfree(scr); return 0; }
        int r = jpeg_decode(data, len, rgba, (int)rgba_sz, scr, (int)need, ow, oh);
        kfree(scr);
        if (r != 0) { kfree(rgba); return 0; }
        return rgba;
    }
    if (len >= 54 && data[0]=='B' && data[1]=='M' &&
        ((uint32_t)data[14]|((uint32_t)data[15]<<8)|((uint32_t)data[16]<<16)|((uint32_t)data[17]<<24)) >= 40) {
        int32_t bw = (int32_t)(((uint32_t)data[18])|((uint32_t)data[19]<<8)|((uint32_t)data[20]<<16)|((uint32_t)data[21]<<24));
        int32_t bh = (int32_t)(((uint32_t)data[22])|((uint32_t)data[23]<<8)|((uint32_t)data[24]<<16)|((uint32_t)data[25]<<24));
        long aw = bw, ah = bh < 0 ? -(long)bh : (long)bh;
        if (aw >= 1 && aw <= 2048 && ah >= 1 && ah <= 2048 && aw * ah <= 1024*1024) {
            long rgba_sz = aw * ah * 4;
            uint8_t *rgba = kmalloc((unsigned long)rgba_sz);
            if (!rgba) return 0;
            int r = bmp_decode(data, len, rgba, (int)rgba_sz, ow, oh);
            if (r != 0) { kfree(rgba); return 0; }
            return rgba;
        }
    }
    { int issvg = 0, lim = len < 512 ? len : 512;
      int s = 0; while (s < lim && (data[s]==' '||data[s]=='\t'||data[s]=='\r'||data[s]=='\n'||
                                    data[s]==0xEF||data[s]==0xBB||data[s]==0xBF)) s++;
      int is_html = 0;
      if (s+5 <= lim && data[s]=='<' && (data[s+1]|32)=='h'&&(data[s+2]|32)=='t'&&(data[s+3]|32)=='m'&&(data[s+4]|32)=='l') is_html = 1;
      if (!is_html && s+2 <= lim && data[s]=='<' && data[s+1]=='!') {
          int k = s+2; while (k < lim && (data[k]==' '||data[k]=='\t')) k++;
          if (k+7 <= lim && (data[k]|32)=='d'&&(data[k+1]|32)=='o'&&(data[k+2]|32)=='c'&&(data[k+3]|32)=='t'&&(data[k+4]|32)=='y'&&(data[k+5]|32)=='p'&&(data[k+6]|32)=='e') is_html = 1;
      }
      if (!is_html)
      for (int i = 0; i + 4 <= lim; i++)
          if (data[i]=='<' && (data[i+1]|32)=='s' && (data[i+2]|32)=='v' && (data[i+3]|32)=='g') { issvg = 1; break; }
      if (issvg) {
          long ocap = 512L*512*4, scap = 256*1024;
          uint8_t *rgba = kmalloc((unsigned long)ocap);
          uint8_t *scr  = kmalloc((unsigned long)scap);
          if (!rgba || !scr) { if (rgba) kfree(rgba); if (scr) kfree(scr); return 0; }
          int w = 0, h = 0;
          int r = svg_decode(data, len, rgba, (int)ocap, scr, (int)scap, &w, &h);
          kfree(scr);
          if (r != 0 || w <= 0 || h <= 0) { kfree(rgba); return 0; }
          long exact = (long)w * h * 4;
          uint8_t *fit = kmalloc((unsigned long)exact);
          if (fit) { memcpy(fit, rgba, (unsigned long)exact); kfree(rgba); *ow = w; *oh = h; return fit; }
          *ow = w; *oh = h; return rgba;
      }
    }
    static const uint8_t pngsig[8] = {0x89,'P','N','G',0x0D,0x0A,0x1A,0x0A};
    int ispng = 0, isgif = 0;
    if (len >= 24) { ispng = 1; for (int i = 0; i < 8; i++) if (data[i] != pngsig[i]) ispng = 0; }
    if (!ispng && len >= 13 && data[0]=='G'&&data[1]=='I'&&data[2]=='F'&&data[3]=='8') isgif = 1;
    if (!ispng && !isgif) return 0;

    int w, h;
    if (ispng) {
        w = (int)(((uint32_t)data[16]<<24)|((uint32_t)data[17]<<16)|((uint32_t)data[18]<<8)|data[19]);
        h = (int)(((uint32_t)data[20]<<24)|((uint32_t)data[21]<<16)|((uint32_t)data[22]<<8)|data[23]);
    } else {
        w = data[6] | (data[7]<<8); h = data[8] | (data[9]<<8);
    }
    if (w <= 0 || h <= 0 || w > 2048 || h > 2048 || (long)w * h > 1024*1024) return 0;
    long rgba_sz = (long)w * h * 4;
    long scr_sz  = ispng ? ((long)(w*4+1)*h + len + 64)
                         : ((long)w*h + 16);
    uint8_t *rgba = kmalloc((unsigned long)rgba_sz);
    uint8_t *scr  = kmalloc((unsigned long)scr_sz);
    if (!rgba || !scr) { if (rgba) kfree(rgba); if (scr) kfree(scr); return 0; }
    int r = ispng ? png_decode(data, len, rgba, (int)rgba_sz, scr, (int)scr_sz, ow, oh)
                  : gif_decode(data, len, rgba, (int)rgba_sz, scr, (int)scr_sz, ow, oh);
    kfree(scr);
    if (r != 0) { kfree(rgba); return 0; }
    return rgba;
}
