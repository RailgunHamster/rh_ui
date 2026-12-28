// One evidence directory per job. Missing targets and stale logs must block a release.
import {execFileSync,spawnSync} from 'node:child_process';
import {mkdirSync,writeFileSync,readFileSync,existsSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {fileURLToPath} from 'node:url';
import {join,resolve} from 'node:path';
import assert from 'node:assert/strict';
const cwd=fileURLToPath(new URL('../',import.meta.url));
const [mode,directory]=process.argv.slice(2);
const targets=['windows','web','android','macos'];
assert(directory && [...targets,'check'].includes(mode),'accept.mjs windows|web|android|macos|check EVIDENCE');
const evidence=resolve(directory);
const git=(...args)=>execFileSync('git',args,{cwd,encoding:'utf8'}).trim();
const digest=b=>createHash('sha256').update(b).digest('hex');
const revision=git('rev-parse','HEAD');
assert.equal(git('status','--porcelain'),'','commit changes before collecting release evidence');
const logName=target=>join(evidence,target+'.log');
const receipt=target=>join(evidence,target+'.json');
const required={
    windows:['text','gpu'],macos:['text'],web:['cargo','bindgen','host'],android:['ndk']
};
const markers={
    text:['sfnt_svg_table_drives_the_real_color_path ... ok','unicode_replace_all_is_one_undo ... ok',
        'audit_tree_without_leaking_input ... ok','composition_is_atomic_and_host_replacement_forgets_history ... ok',
        'nested_curve_references_are_checked ... ok','portable_assets_are_transactional_and_checked_before_use ... ok',
        'GraphemeBreakTest 17.0.0 766 checked, 0 failed','LineBreakTest 15.0.0 7654 checked, 0 failed',
        'BidiCharacterTest 16.0.0 91707 checked, 0 failed','BidiTest 16.0.0 770241 checked, 0 failed',
        'pinned_world_fonts_and_cache_limits ... ok','rh-ui-benchmark '],
    gpu:['create_screen_pipelines_on_device ... ok','draw_and_reuse_atlas ... ok'],
    host:['WASM: font, layout, draw commands, memory, accessibility, focus and click passed.'],
    ndk:['sfnt_svg_table_drives_the_real_color_path ... ok','audit_tree_without_leaking_input ... ok',
        'composition_is_atomic_and_host_replacement_forgets_history ... ok','android_emoji_clusters_reach_real_color_tiles ...','"name":"android_system"']
};
function validate(target,steps,output){
    assert.deepEqual(steps,required[target]);
    for(const step of steps)for(const marker of markers[step]||[])assert(output.includes(marker),'missing '+marker);
    assert(!/test result: FAILED|^error: /m.test(output));
    if(target==='android'){
        const last=JSON.parse(output.trim().split('\n').at(-1));
        assert(last.sdk>=26 && last.results.length===4 && last.results.every(r=>r.exit===0&&r.passed>0) && last.results.some(r=>r.name==='android_system'&&r.passed>=3));
    }
}
if(mode==='check'){
    const status={};
    for(const target of targets){
        status[target]='not_run';
        if(!existsSync(receipt(target)))continue;
        try{
            const r=JSON.parse(readFileSync(receipt(target)));
            const log=readFileSync(logName(target));
            assert.equal(r.revision,revision);
            assert.equal(r.target,target);
            assert.equal(r.sha256,digest(log));
            assert.equal(r.status,'passed');
            validate(target,r.steps,log.toString());
            status[target]='passed';
        }catch{ status[target]='failed'; }
    }
    console.log(JSON.stringify({revision,status}));
    if(!targets.every(t=>status[t]==='passed'))process.exitCode=1;
} else {
    if(mode==='windows')assert.equal(process.platform,'win32');
    if(mode==='macos')assert.equal(process.platform,'darwin');
    mkdirSync(evidence,{recursive:true});
    assert(!existsSync(receipt(mode)) && !existsSync(logName(mode)),'evidence already exists');
    const steps=[];
    let output='',status='failed';
    function run(step,bin,...args){
        const p=spawnSync(bin,args,{cwd,encoding:'utf8',maxBuffer:64*1024*1024});
        output+='\n'+step+' exit='+p.status+'\n'+(p.stderr||'')+'\n'+(p.stdout||'');
        if(p.error)throw p.error;
        assert.equal(p.status,0,step);
        steps.push(step);
    }
    try{
        if(mode==='android')run('ndk',process.execPath,'scripts/test-android.mjs');
        else if(mode==='web'){
            const dir=resolve(process.env.CARGO_TARGET_DIR||join(cwd,'target'));
            const out=join(evidence,'wasm');
            assert(process.env.RH_UI_WEB_FONT);
            run('cargo','cargo','build','--locked','--offline','--target','wasm32-unknown-unknown','-p','rh_ui_cordis');
            run('bindgen',process.env.WASM_BINDGEN||'wasm-bindgen','--target','nodejs','--out-dir',out,join(dir,'wasm32-unknown-unknown/debug/rh_ui_cordis.wasm'));
            run('host',process.execPath,'scripts/test-web.cjs',join(out,'rh_ui_cordis.js'),process.env.RH_UI_WEB_FONT);
        }else{
            run('text',process.execPath,'scripts/test-text.mjs');
            if(mode==='windows')run('gpu','cargo','test','--offline','--locked','-p','rh_ui_vulkan','-p','rh_ui_wgpu','--','--ignored','--nocapture');
        }
        validate(mode,steps,output);
        assert.equal(git('rev-parse','HEAD'),revision);
        assert.equal(git('status','--porcelain'),'');
        status='passed';
    } finally {
        writeFileSync(logName(mode),output,{flag:'wx'});
        const r={revision,target:mode,steps,status,sha256:digest(output)};
        writeFileSync(receipt(mode),JSON.stringify(r,null,2)+'\n',{flag:'wx'});
        console.log(JSON.stringify(r));
    }
}
