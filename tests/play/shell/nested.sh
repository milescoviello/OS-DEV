echo nested $FOO
set -e
false || echo caught
false
echo never reached
