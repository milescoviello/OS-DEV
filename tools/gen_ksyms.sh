#!/bin/sh
echo '#include "ksyms.h"'
echo 'const struct ksym ksyms[] = {'
sed -nE 's/"//g; s/^([0-9a-f]+) [tT] (.*)$/{0x\1UL,"\2"},/p'
echo '};'
echo 'const int ksyms_count = (int)(sizeof(ksyms)/sizeof(ksyms[0]));'
