const http = require('http');
http.get('http://example.com/', response => {
    let length = 0;
    response.on('data', data => { length += data.length; });
    response.on('end', () => console.log('LXNODEHTTP:', response.statusCode, length));
}).on('error', error => console.log('LXNODEHTTP-ERR:', error.message));
