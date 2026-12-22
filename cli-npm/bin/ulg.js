#!/usr/bin/env node
const path=require('path'),fs=require('fs'),{spawnSync}=require('child_process');
const exe=path.join(__dirname,'native',process.platform==='win32'?'ulg.exe':'ulg');
if(!fs.existsSync(exe)){console.error('ulg binary missing. Reinstall: npm i -g @urmatetech/ulg-cli');process.exit(1);}
process.exit(spawnSync(exe,process.argv.slice(2),{stdio:'inherit'}).status??1);
