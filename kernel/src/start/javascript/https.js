const https = require('https');
https.get('https://example.com/', response => {
    let length = 0;
    response.on('data', data => { length += data.length; });
    response.on('end', () => console.log('LXNODETLS:', response.statusCode, length));
}).on('error', error => console.log('LXNODETLS-ERR:', error.message));
