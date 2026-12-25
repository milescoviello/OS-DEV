# set -e (errexit) demo -- run it with:  source SETE.SH
echo sete: start
set -e
if false; then echo unreached; fi
echo sete: a failing if-condition is exempt (still here)
false || echo sete: a guarded failure is exempt too
false
echo sete: THIS MUST NOT PRINT
