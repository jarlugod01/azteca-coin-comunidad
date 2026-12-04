import {root,txid} from './proof.mjs';
const $=id=>document.getElementById(id);
const el=(tag,text)=>{const e=document.createElement(tag);e.textContent=text;return e};
let archive,view=[],endpoint='',chain='',tab='blocks',busy=false;
const short=s=>s.slice(0,12)+'…'+s.slice(-8);
const date=s=>new Date(s).toLocaleString('es-MX');
function button(text,fn){const b=el('button',text);b.className='link';b.onclick=()=>task(fn);return b}
async function task(fn){if(busy)return;busy=true;$('msg').textContent='';try{await fn()}catch(e){$('msg').textContent=e.message}finally{busy=false}}
async function rpc(base,path,params={}){const url=new URL(base.replace(/\/$/,'')+'/'+path);for(const [k,v] of Object.entries(params))url.searchParams.set(k,v);
 const res=await fetch(url,{credentials:'omit',referrerPolicy:'no-referrer',signal:AbortSignal.timeout(9000)});if(!res.ok)throw Error('El nodo devolvió HTTP '+res.status);const data=await res.json();if(data.error)throw Error(data.error.data||data.error.message);return data.result}
async function blockAt(base,height){const [b,r]=await Promise.all([rpc(base,'block',{height}),rpc(base,'block_results',{height})]);
 if(String(b.block.header.height)!==String(height)||String(r.height)!==String(height))throw Error('La altura devuelta por el nodo es inconsistente.');
 const txs=b.block.data.txs||[],codes=(r.txs_results||[]).map(x=>Number(x.code||0));
 if(codes.length!==txs.length)throw Error('Faltan resultados de ejecución en el nodo.');
 return {id:b.block_id.hash,header:b.block.header,txs,codes}}
async function index(b){b.ids=await Promise.all(b.txs.map(txid));return b}
function render(){const bs=[...view].reverse(), txTab=tab==='txs';$('blocks').setAttribute('aria-pressed',!txTab);$('txs').setAttribute('aria-pressed',txTab);
 $('height').textContent='#'+bs[0].header.height;$('count').textContent=bs.reduce((n,b)=>n+b.ids.length,0);$('source').textContent=endpoint?'Nodo conectado':'Archivo de ensayo';
 const tr=document.createElement('tr');(txTab?['Transacción','Bloque','Ejecución']:['Bloque','Hora local','Transacciones','Hash de bloque']).forEach(h=>tr.append(el('th',h)));$('cols').replaceChildren(tr);$('rows').replaceChildren();
 function row(cells){const r=document.createElement('tr');cells.forEach(v=>{const td=document.createElement('td');td.append(v);r.append(td)});$('rows').append(r)}
 for(const b of bs){if(txTab){b.ids.forEach((id,i)=>row([button(short(id),()=>details(b,i)),b.header.height,b.codes[i]===0?'Aceptada':'Fallida']))}else row([button('#'+b.header.height,()=>details(b)),date(b.header.time),String(b.ids.length),el('code',short(b.id))])}
 if(!$('rows').children.length)row(['Sin transacciones en los bloques cargados.'])}
async function details(b,i){const d=$('detalle');d.replaceChildren();d.hidden=false;d.append(el('h2',i===undefined?'Bloque #'+b.header.height:'Verificación de transacción'));
 const line=(k,v)=>d.append(el('p',k+' · '+v));line('Red',b.header.chain_id);line('Altura',b.header.height);line('Hash del bloque',b.id);line('Hora local',date(b.header.time));
 if(i===undefined){line('Transacciones',b.txs.length);b.ids.forEach((id,j)=>{const p=el('p','');p.append(button(id,()=>details(b,j)));d.append(p)})}
 else{line('SHA-256 de la transacción',b.ids[i]);const computed=await root(b.txs);line('Raíz calculada',computed);line('Raíz del encabezado',b.header.data_hash);
 line('Inclusión',computed===b.header.data_hash.toUpperCase()?'Coincide con el encabezado de la fuente consultada':'Falló la comprobación');line('Ejecución reportada',b.codes[i]===0?'Aceptada (código 0)':'Fallida, código '+b.codes[i]);}
 d.append(button('Contrastar este bloque con mi nodo',async()=>{const peer=readURL();const other=await blockAt(peer,b.header.height);
 if(other.header.chain_id!==b.header.chain_id||other.id!==b.id||other.header.data_hash!==b.header.data_hash)throw Error('El nodo consultado devuelve otra red o un bloque diferente.');
 if(i!==undefined&&(await txid(other.txs[i])!==b.ids[i]||await root(other.txs)!==other.header.data_hash.toUpperCase()||other.codes[i]!==b.codes[i]))throw Error('El nodo no confirma esta transacción y resultado.');
 line('Contraste',new URL(peer).host+' coincide con el bloque'+(i===undefined?'':' y la transacción')+'.')}));
 d.scrollIntoView({block:'nearest'})}
function readURL(){const value=$('rpc').value.trim();if(!value)throw Error('Escribe la dirección de tu nodo en «Consultar mi nodo».');const u=new URL(value);
 if(u.username||u.password||u.search||u.hash||!(['https:','http:'].includes(u.protocol)))throw Error('Usa una dirección RPC HTTP o HTTPS sin credenciales.');return u.href}
async function search(){const q=$('q').value.trim();let b;if(/^\d{1,18}$/.test(q)){b=view.find(x=>x.header.height===q);if(!b&&endpoint)b=await index(await blockAt(endpoint,q));if(b&&b.header.chain_id===chain)return details(b)}
 else if(/^(0x)?[0-9a-f]{64}$/i.test(q)){const id=q.replace(/^0x/i,'').toUpperCase();b=view.find(x=>x.ids.includes(id));
 if(!b&&endpoint){const r=await rpc(endpoint,'tx',{hash:'0x'+id});b=await index(await blockAt(endpoint,r.height))}
 if(b&&b.header.chain_id===chain&&b.ids.includes(id))return details(b,b.ids.indexOf(id))}
 else throw Error('Introduce una altura o un hash SHA-256 de 64 caracteres.');
 throw Error('No se encontró en la fuente consultada. Puedes conectar un nodo con historial.')}
$('buscar').onsubmit=e=>{e.preventDefault();task(async()=>{$('detalle').hidden=true;await search()})};
$('connect').onsubmit=e=>{e.preventDefault();task(async()=>{const url=readURL(),s=await rpc(url,'status'),n=Number(s.sync_info.latest_block_height);if(!Number.isSafeInteger(n)||n<1)throw Error('El nodo aún no tiene bloques.');
 const blocks=await Promise.all(Array.from({length:Math.min(10,n)},(_,i)=>blockAt(url,n-Math.min(10,n)+1+i).then(index)));
 if(blocks.some(b=>b.header.chain_id!==s.node_info.network))throw Error('La red cambió durante la consulta.');
 endpoint=url;chain=s.node_info.network;view=blocks;$('detalle').hidden=true;render();$('msg').textContent='Red conectada: '+chain;})};
for(const name of ['blocks','txs'])$(name).onclick=()=>{tab=name;render()};
function reset(){endpoint='';chain=archive.chain;view=archive.blocks;$('detalle').hidden=true;render()}
$('reset').onclick=()=>task(reset);
await task(async()=>{archive=await(await fetch('bloques.json')).json();await Promise.all(archive.blocks.map(index));reset()});
