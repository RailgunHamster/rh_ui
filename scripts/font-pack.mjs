// Prepare a directory offline from google/fonts or explicitly download from the pinned revision.
// node scripts/font-pack.mjs DEST (--source DIR | --download) [--all | Name ...]
import {readFile,writeFile,mkdir,mkdtemp,rename,rm,lstat} from 'node:fs/promises';
import {resolve,dirname,join} from 'node:path';
import {createHash} from 'node:crypto';
import assert from 'node:assert/strict';
const lock=JSON.parse(await readFile(new URL('./noto.lock.json',import.meta.url),'utf8'));
const [destination,mode,...names]=process.argv.slice(2);
assert(destination && ['--download','--source'].includes(mode),'Specify output directory and --source DIR or --download');
const source=mode==='--source'?names.shift():null;
assert(mode==='--download'||source);
assert.match(lock.revision,/^[0-9a-f]{40}$/);
const starter=['NotoSans','NotoSansSC','NotoSansJP','NotoSansKR','NotoSansTC','NotoSansArabic','NotoSansHebrew','NotoSansDevanagari','NotoSansBengali','NotoSansThai','NotoSansKhmer','NotoSansMyanmar','NotoSansEthiopic','NotoSansSymbols2','NotoSansMath','NotoColorEmoji'];
const selection=names.length===1&&names[0]==='--all'?[...new Set([...starter,...lock.faces.map(f=>f.name)])]:names.length?names:starter;
assert.equal(selection.length,new Set(selection).size);
const faces=selection.map(name=>{
    const f=lock.faces.find(f=>f.name===name);
    assert(f,'unknown face: '+name);
    assert.match(f.file,/^ofl\/noto[a-z0-9]+\/[A-Za-z0-9\[\],_-]+\.ttf$/);
    return f;
});
const out=resolve(destination);
assert(!await lstat(out).catch(e=>{if(e.code!=='ENOENT')throw e}),'output must not exist');
await mkdir(dirname(out),{recursive:true});
const tmp=await mkdtemp(join(dirname(out),'.noto-'));
let bytes=0;
async function copy(file,expected){
    let b;
    if(source)b=await readFile(join(source,file));
    else {
        const url='https://raw.githubusercontent.com/google/fonts/'+lock.revision+'/'+file.split('/').map(encodeURIComponent).join('/');
        const response=await fetch(url,{redirect:'error',signal:AbortSignal.timeout(120000)});
        assert(response.ok,file+' '+response.status);
        b=Buffer.from(await response.arrayBuffer());
    }
    assert.equal(createHash('sha256').update(b).digest('hex'),expected,file);
    bytes+=b.length;
    assert(bytes<=256*1024*1024);
    const dest=join(tmp,file);
    await mkdir(dirname(dest),{recursive:true});
    await writeFile(dest,b,{flag:'wx'});
}
try {
    const fonts=[];
    for(const {name,file,sha256,license} of faces){
        await copy(file.replace(/[^/]+$/,'OFL.txt'),license);
        await copy(file,sha256);
        fonts.push({name:'World-'+name,path:file,sha256});
    }
    await writeFile(join(tmp,'pack.json'),JSON.stringify({fonts},null,2)+'\n');
    await rename(tmp,out);
    console.log(JSON.stringify({revision:lock.revision,faces:fonts.length,bytes}));
} catch(error) {
    await rm(tmp,{recursive:true,force:true});
    throw error;
}
