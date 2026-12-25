const kept = [];
let total = 0;
for (let round = 0; round < 12; round++) {
    const buffers = [];
    for (let i = 0; i < 24; i++) {
        buffers.push(Buffer.alloc(1 << 20, round + i));
        total += 1 << 20;
    }
    kept.push(buffers[0]);
    if (global.gc) global.gc();
}
const sum = kept.reduce((sum, buffer) => sum + buffer[0], 0);
console.log('LXNODEHEAP:', total >> 20, 'MiB churned, keep', kept.length, 'sum', sum);
