const fs=require('fs'),path=require('path'),https=require('https'),{execFileSync}=require('child_process');
const REPO='xgauravyaduvanshii/urmate-local-gateway';
const target={win32:'x86_64-pc-windows-msvc',linux:'x86_64-unknown-linux-gnu'}[process.platform];
if(!target||process.arch!=='x64'){console.warn(`[ulg-cli] No prebuilt binary for ${process.platform}/${process.arch}. Download from https://github.com/${REPO}/releases`);process.exit(0);}
function get(url){return new Promise((res,rej)=>{https.get(url,{headers:{'User-Agent':'ulg-cli'}},r=>{if(r.statusCode>=300&&r.statusCode<400)return get(r.headers.location).then(res,rej);const c=[];r.on('data',d=>c.push(d));r.on('end',()=>res({status:r.statusCode,body:Buffer.concat(c)}));}).on('error',rej);});}
(async()=>{try{
 const rel=JSON.parse((await get(`https://api.github.com/repos/${REPO}/releases/latest`)).body);
 const asset=(rel.assets||[]).find(a=>a.name.endsWith(`${target}.tar.gz`));
 if(!asset)throw new Error('binary asset not found in latest release');
 const tgz=path.join(__dirname,'ulg.tar.gz');fs.writeFileSync(tgz,(await get(asset.browser_download_url)).body);
 const out=path.join(__dirname,'..','bin','native');fs.mkdirSync(out,{recursive:true});
 execFileSync('tar',['-xzf',tgz,'-C',out,'--strip-components=1']);fs.unlinkSync(tgz);
 const exe=path.join(out,process.platform==='win32'?'ulg.exe':'ulg');if(process.platform!=='win32')fs.chmodSync(exe,0o755);
 console.log(`[ulg-cli] Installed gateway binary ${rel.tag_name}`);
}catch(e){console.warn('[ulg-cli] Binary download failed:',e.message,'\nDownload manually: https://github.com/'+REPO+'/releases');}})();
