# sed -i (in-place edit) demo -- run it with:  source SEDI.SH
echo one two three > /tmp/SEDT.TXT
echo sedi before:; cat /tmp/SEDT.TXT
sed -i 's/two/TWO/' /tmp/SEDT.TXT
echo sedi after:; cat /tmp/SEDT.TXT
