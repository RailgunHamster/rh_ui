// Audit the complete resolved dependency graph, including indirect and renamed packages.
import {execFileSync} from 'node:child_process';
import {realpathSync} from 'node:fs';
import {dirname, isAbsolute, relative, sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import assert from 'node:assert/strict';

const cwd=realpathSync(dirname(dirname(fileURLToPath(import.meta.url))));
const meta=JSON.parse(execFileSync('cargo',['metadata','--locked','--format-version','1'],{
    cwd,encoding:'utf8',maxBuffer:32*1024*1024
}));
function inside(p) {
    const r=relative(cwd,realpathSync(p));
    assert(!isAbsolute(r)&&r!=='..'&&!r.startsWith('..'+sep),'path outside repository: '+p);
}
const forbidden=n=>/^(rh_(world|core|runtime|adaptive|render|engine|display_api|localization)(_|$)|rhtrade($|[-_]))/i.test(n.replaceAll('-','_'));
const members=new Set(meta.workspace_members);
for(const pkg of meta.packages){
    assert(!forbidden(pkg.name),pkg.name);
    if(pkg.source===null||members.has(pkg.id)){
        inside(pkg.manifest_path);
        for(const target of pkg.targets)inside(target.src_path);
        for(const dep of pkg.dependencies){
            assert(!forbidden(dep.name),dep.name);
            if(dep.path)inside(dep.path);
        }
    }
    if(pkg.source?.startsWith('git+')){
        assert(pkg.source.startsWith('git+https://github.com/RailgunHamster/rh-cordis.git?tag=v0.1.2#'),pkg.source);
    }
}
const graph=new Map(meta.resolve.nodes.map(n=>[n.id,n.dependencies]));
const names=new Map(meta.packages.map(p=>[p.id,p.name]));
function tree(name){
    const root=[...members].find(id=>names.get(id)===name);
    assert(root,'missing '+name);
    const seen=new Set([root]);
    for(const id of seen)for(const next of graph.get(id))seen.add(next);
    return new Set([...seen].map(id=>names.get(id)));
}
for(const [name,banned] of Object.entries({
    rh_text:['rh_ui','wgpu','ash','rh-cordis'],
    rh_ui:['wgpu','ash','rh-cordis'],
    rh_ui_frame:['rh_ui','rh_text','wgpu','ash'],
    rh_ui_cordis:['wgpu','ash'],
    rh_ui_vulkan:['wgpu','rh_ui','rh_text'],
    rh_ui_host_example:['rh_ui','rh_text','rh_ui_cordis','wgpu','ash']
})){
    const linked=tree(name);
    for(const dep of banned)assert(!linked.has(dep),name+' pulled in '+dep);
}
console.log('Dependency audit passed for '+members.size+' members and '+meta.packages.length+' resolved packages.');
