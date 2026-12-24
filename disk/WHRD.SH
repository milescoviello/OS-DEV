# while read demo -- run it with:  source WHRD.SH
echo alpha > /tmp/LINES.TXT
echo beta >> /tmp/LINES.TXT
echo gamma >> /tmp/LINES.TXT
echo single var:
while read x; do echo got: $x; done < /tmp/LINES.TXT
echo one two three > /tmp/COLS.TXT
echo four five six >> /tmp/COLS.TXT
echo multi var:
while read a b; do echo a=$a b=$b; done < /tmp/COLS.TXT
