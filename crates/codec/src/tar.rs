const BLOCK: usize = 512;
const MAX_NAME: usize = 100;

fn octal(field: &[u8]) -> usize {
    let digits = field.iter().skip_while(|&&byte| byte == b' ').take_while(|byte| matches!(byte, b'0'..=b'7'));
    digits.fold(0, |value, digit| value * 8 + usize::from(digit - b'0'))
}

/// Hands every regular file to `file` and returns how many there were. A cut archive gives the files before the cut.
pub fn extract(archive: &[u8], mut file: impl FnMut(&[u8], &[u8])) -> Option<usize> {
    if archive.len() < BLOCK {
        return None;
    }
    let (mut rest, mut count, mut empty_blocks) = (archive, 0, 0);
    while let Some((header, after)) = rest.split_first_chunk::<BLOCK>() {
        rest = after;
        if header[0] == 0 {
            empty_blocks += 1;
            if empty_blocks == 2 {
                break;
            }
            continue;
        }
        empty_blocks = 0;
        let name = header[..MAX_NAME].split(|&byte| byte == 0).next().unwrap_or_default();
        let size = octal(&header[124..136]);
        let Some(data) = rest.get(..size) else { break };
        if matches!(header[156], 0 | b'0') {
            file(name, data);
            count += 1;
        }
        rest = rest.get(size.next_multiple_of(BLOCK)..).unwrap_or_default();
    }
    Some(count)
}
