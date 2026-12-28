// Run under the host's Android device lease. No default device, install, reboot or UI events.
import {execFileSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {createHash,randomBytes} from 'node:crypto';
import assert from 'node:assert/strict';
import {fileURLToPath} from 'node:url';
const cwd=fileURLToPath(new URL('../',import.meta.url));
const serial=process.env.RH_UI_ADB_SERIAL;
assert(serial && !serial.startsWith('-'),'explicit leased serial required');
const adb=(...args)=>execFileSync('adb',['-s',serial,...args],{encoding:'utf8',timeout:150000}).trim();
const abi=adb('shell','getprop','ro.product.cpu.abi');
const sdk=Number(adb('shell','getprop','ro.build.version.sdk'));
assert(['arm64-v8a','x86_64'].includes(abi) && sdk>=26);
const bins=[];
for(const opts of [['--lib','-p','rh_ui_frame','-p','rh_text','-p','rh_ui'],['-p','rh_text','--test','android_system']]){
    const raw=execFileSync('cargo',['ndk','-t',abi,'-p','26','test','--offline','--locked','--no-run','--message-format=json',...opts],
        {cwd,encoding:'utf8',maxBuffer:32*1024*1024,stdio:['ignore','pipe','inherit']});
    for(const line of raw.trim().split(/\r?\n/)){
        const a=JSON.parse(line);
        if(a.executable && a.profile.test)bins.push([a.target.name,a.executable]);
    }
}
assert.deepEqual(bins.map(([name])=>name).sort(),['android_system','rh_text','rh_ui','rh_ui_frame']);
const hash=b=>createHash('sha256').update(b).digest('hex');
const results=[];
for(const [name,bin] of bins){
    const digest=hash(readFileSync(bin));
    const target='/data/local/tmp/rhui-'+randomBytes(12).toString('hex');
    try {
        adb('push',bin,target);
        assert.equal(adb('shell','sha256sum',target).split(/\s/)[0],digest);
        adb('shell','chmod','500',target);
        const log=adb('shell',target,'--test-threads=1','--nocapture');
        console.log(log);
        const counters=log.match(/test result: ok\. (\d+) passed; 0 failed; (\d+) ignored/);
        assert(counters && Number(counters[1])>0,name);
        results.push({name,digest,passed:+counters[1],ignored:+counters[2],exit:0});
    }catch(e){
        console.error(String(e.stdout||e.message));
        results.push({name,digest,exit:e.status||1});
        process.exitCode=1;
    }finally{adb('shell','rm','-f',target);}
}
console.log(JSON.stringify({abi,sdk,results}));
