use alloc::vec::Vec;

use crate::platform::Platform;

const START: &[u8] = br#"<html><head><title>OS-DEV Start</title><style> h1 { color: #2C66D6 }  dd { color: #555555 }  .new { color: #006400; font-weight: bold } </style></head><body><h1>OS-DEV Browser</h1><p>Press <b>?</b> (or Ctrl-F to find) for keyboard shortcuts.</p><p class="new">This very page is rendered + styled by the from-scratch HTML/CSS engine. The OS runs <b>id Software's DOOM and Quake</b> as windowed apps (with sound), plus thirty-odd more &mdash; a piano, a music jukebox, a maze, a Mandelbrot explorer, an ASCII paint, a text adventure, a typing test, Simon, tic-tac-toe against an unbeatable AI, and Blackjack.</p><p>A from-scratch browser on a from-scratch OS, now over <b>real HTTPS</b> (a from-scratch TLS 1.3 client). Some pages that work:</p><dl><dt><a href="https://text.npr.org">https://text.npr.org</a></dt><dd>a LIVE news site over HTTPS &mdash; real headlines you can click</dd><dt><a href="https://danluu.com">https://danluu.com</a></dt><dd>a text-rich blog (minimal HTML, renders great)</dd><dt><a href="https://example.com">https://example.com</a></dt><dd>the classic example page, over TLS</dd><dt><a href="https://www.gnu.org">https://www.gnu.org</a></dt><dd>the GNU project (follow its links too)</dd><dt><a href="http://example.com">http://example.com</a></dt><dd>the same page over plain HTTP</dd><dt><a href="http://info.cern.ch/hypertext/WWW/TheProject.html">The WWW Project</a></dt><dd>the original 1991 page about the World Wide Web</dd><dt><a href="file:README.TXT">file:README.TXT</a></dt><dd>a local file on the disk</dd><dt><a href="file:help.htm">file:help.htm</a></dt><dd>a built-in <b>help/manual</b> &mdash; apps, shell commands, and keyboard shortcuts (styled by the CSS engine)</dd><dt><a href="file:index.htm">Local demos</a></dt><dd>lists, tables, entities, colour, forms, inline code, and PNG / GIF / JPEG images &mdash; all rendered from scratch</dd><dt><a href="file:jstest.htm">file:jstest.htm</a></dt><dd>a page whose content is generated <b>live by JavaScript</b> (a from-scratch JS interpreter runs its &lt;script&gt;)</dd><dt><a href="file:jsclick.htm">file:jsclick.htm</a></dt><dd>links that <b>run JavaScript on click</b> (a from-scratch JS engine: arrows, JSON, try/catch &mdash; also at the shell: <tt>js</tt>)</dd><dt><a href="file:anim.gif">anim.gif</a></dt><dd>an animated GIF; <a href="file:pphoto.jpg">pphoto.jpg</a> a progressive JPEG; <a href="file:inter.png">inter.png</a> an interlaced PNG</dd>"#;
const END: &[u8] = br#"</dl><hr><p>This browser renders <b>bold</b> and <i>italic</i> text. Type a host (or file:NAME) and Enter, or click a link. Keyboard: Tab/n next link, p previous, Enter to follow, Backspace or &lt; to go back, &gt; forward, s to save, a to bookmark, \ to find text. Bookmarks live in a SITES file (one URL per line).</p></body></html>"#;
pub const BOOKMARKS: &[u8] = b"SITES";
pub const MAX_BOOKMARKS: usize = 64 << 10;

pub fn page(platform: &mut impl Platform) -> Vec<u8> {
    let mut html = START.to_vec();
    let bookmarks = platform.read_file(BOOKMARKS, MAX_BOOKMARKS).unwrap_or_default();
    for url in bookmarks.split(|byte| matches!(byte, b'\n' | b'\r')).filter(|url| !url.is_empty()) {
        let scheme: &[u8] = if crate::address::is_absolute(url) { b"" } else { b"http://" };
        html.extend([b"<dt><a href=\"", scheme, url, b"\">", url, b"</a></dt><dd>bookmark</dd>"].concat());
    }
    html.extend_from_slice(END);
    html
}
