const net = require('net');
const server = net.createServer(client => client.on('data', data => client.write('echo:' + data)));
server.listen('/nodesock', () => {
    const client = net.connect('/nodesock', () => client.write('ping'));
    client.on('data', data => {
        console.log('LXNODESOCK:', data.toString());
        client.end();
        server.close();
    });
});
