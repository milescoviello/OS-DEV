# grep -w / -q demo -- run it with:  source GREPW.SH
echo cat > /tmp/G.TXT
echo category >> /tmp/G.TXT
echo bobcat >> /tmp/G.TXT
echo one cat two >> /tmp/G.TXT
echo == grep -w cat (whole word only) ==
grep -w cat /tmp/G.TXT
echo == grep -q cat ==
grep -q cat /tmp/G.TXT
echo status=$?
echo == grep -q dog ==
grep -q dog /tmp/G.TXT
echo status=$?
