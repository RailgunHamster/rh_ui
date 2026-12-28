// node scripts/test-web.cjs <wasm-bindgen --target nodejs output JS> <path to test TTF or TTC>
const fs = require('node:fs');
const assert = require('node:assert/strict');
const {Screens} = require(require('node:path').resolve(process.argv[2]));
const screens = new Screens();
const send = msg => Buffer.from(screens.call(Buffer.from(JSON.stringify({view:1,...msg}))));
const request = msg => JSON.parse(send(msg).toString());
try {
    request({op:'create',width:500,height:120});
    const font = Buffer.concat([Buffer.alloc(12),fs.readFileSync(process.argv[3])]);
    font.write('FONT');
    font.writeUInt32LE(1,4);
    screens.call(font);
    request({op:'load',rhui:'<Panel class="page"><Button class="item" id="go" @click="go"><Text>Test UI</Text></Button></Panel>',
        rhss:'.page{width:100%;height:100%;background:#fafafa;} .item{width:240px;height:60px;background:#447799;}'});
    const frame = send({op:'frame'});
    assert.equal(frame.toString('utf8',0,4),'RHF1');
    assert(frame.readUInt32LE(24)>0,'expected font glyphs');
    assert(frame.readUInt32LE(28)>0,'expected panels');
    const diagnostics = request({op:'inspect'});
    assert.equal(diagnostics.protocol,'RHF1');
    assert(diagnostics.memory.faces > 0);
    assert(diagnostics.memory.shape_bytes <= diagnostics.memory.shape_budget);
    const tree = request({op:'accessibility'});
    const button = tree.nodes.find(n => n.role==='button');
    assert(button && typeof button.node==='string' && BigInt(button.node)>0n);
    const focus = request({op:'assist',node:button.node,action:'Focus'});
    assert.equal(focus.handled,true);
    assert.equal(focus.focused,button.node);
    assert.equal(request({op:'click',x:24,y:24}).dispatched_command,'go');
    assert.equal(request({op:'close'}),true);
    console.log('WASM: font, layout, draw commands, memory, accessibility, focus and click passed.');
} finally {
    screens.free();
}
