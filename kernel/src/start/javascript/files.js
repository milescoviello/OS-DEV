const fs = require('fs');
fs.writeFileSync('/nodetest.txt', 'hello from node in OS-DEV\n');
const text = fs.readFileSync('/nodetest.txt', 'utf8');
console.log('LXNODEFS:', text.trim().length, fs.statSync('/nodetest.txt').size, fs.readdirSync('/').length > 0);
