use super::arithmetic::number;

struct Words<'a, 'b> {
    words: &'a [&'b [u8]],
    is_file: &'a dyn Fn(u8, &[u8]) -> bool,
}

fn compare(first: &[u8], operator: &[u8], second: &[u8]) -> Option<bool> {
    let numbers = || (number(first), number(second));
    Some(match operator {
        b"=" | b"==" => first == second,
        b"!=" => first != second,
        b"-eq" => numbers().0 == numbers().1,
        b"-ne" => numbers().0 != numbers().1,
        b"-lt" => numbers().0 < numbers().1,
        b"-gt" => numbers().0 > numbers().1,
        b"-le" => numbers().0 <= numbers().1,
        b"-ge" => numbers().0 >= numbers().1,
        _ => return None,
    })
}

impl Words<'_, '_> {
    fn take(&mut self, len: usize) {
        self.words = &self.words[len..];
    }

    fn take_if(&mut self, word: &[u8]) -> bool {
        let is_next = self.words.first() == Some(&word);
        self.take(is_next.into());
        is_next
    }

    fn simple(&mut self) -> bool {
        let mut is_negated = false;
        while self.take_if(b"!") {
            is_negated = !is_negated;
        }
        let (result, len) = match self.words {
            [first, operator, second, ..] if let Some(result) = compare(first, operator, second) => (result, 3),
            [[b'-', question], word, ..] if b"zndefsrwx".contains(question) => {
                let answer = match question {
                    b'z' => word.is_empty(),
                    b'n' => !word.is_empty(),
                    _ => (self.is_file)(*question, word),
                };
                (answer, 2)
            }
            [word, ..] => (!word.is_empty(), 1),
            [] => (false, 0),
        };
        self.take(len);
        result != is_negated
    }
}

pub fn evaluate(words: &[&[u8]], is_file: &dyn Fn(u8, &[u8]) -> bool) -> bool {
    let mut words = Words { words, is_file };
    let mut is_true = false;
    loop {
        let mut are_all = words.simple();
        while words.take_if(b"-a") {
            are_all &= words.simple();
        }
        is_true |= are_all;
        if !words.take_if(b"-o") {
            return is_true;
        }
    }
}
