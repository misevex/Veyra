const fs=require("fs"),path=require("path"),cp=require("child_process");
const out=__dirname, sys=path.join(process.env.WINDIR,"System32");
const rd=(b,o)=>b.readUInt32LE(o);
function exportNames(file){
 const b=fs.readFileSync(file),p=rd(b,60),n=b.readUInt16LE(p+6),s=p+24+b.readUInt16LE(p+20);
 const opt=p+24,plus=b.readUInt16LE(opt)===0x20b, exportRva=rd(b,opt+(plus?112:96));
 if(!exportRva)return [];
 const offset=rva=>{for(let i=0;i<n;i++){let q=s+40*i,v=rd(b,q+12),size=Math.max(rd(b,q+8),rd(b,q+16));if(rva>=v&&rva<v+size)return rd(b,q+20)+rva-v;}throw Error("Bad RVA "+rva)};
 const e=offset(exportRva), count=rd(b,e+24), names=offset(rd(b,e+32));
 let arr=[];for(let i=0;i<count;i++){let q=offset(rd(b,names+i*4));let end=b.indexOf(0,q);let name=b.toString("ascii",q,end);if(!/[\s="]/.test(name))arr.push(name);}return arr;
}
for(const name of process.argv.slice(2)){
 const dll=name.toLowerCase()+(name==="winspool"?".drv":".dll"), file=path.join(sys,dll);
 if(!fs.existsSync(file)){console.error("Missing DLL: "+file);continue;}
 const def=path.join(out,name+".def"),lib=path.join(out,name+".lib");
 if(fs.existsSync(lib))continue;
 fs.writeFileSync(def,"LIBRARY "+dll+"\nEXPORTS\n"+exportNames(file).filter(n=>n!=="_fltused").map(n=>"  "+n).join("\n")+"\n");
 const r=cp.spawnSync(path.join(out,"lld-link.exe"),["/lib","/def:"+def,"/machine:x64","/out:"+lib],{encoding:"utf8"});
 if(r.status!==0)throw Error(r.stderr||r.stdout);console.log(name+" import library created");
}

