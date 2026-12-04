// Comprobación local independiente de los datos de ensayo guardados.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createHash, verify} from 'node:crypto';
import {root,txid} from './explorador/proof.mjs';
const read = path => readFileSync(new URL(path,import.meta.url));
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const raw = read('genesis-ensayo-rc2.json');
const pin = '84e4336c9b306fa0f9aa613ca7ae18b0f292bc1b950cffd6cbd141c71cdf6317';
assert.equal(hash(raw),pin);
const g=JSON.parse(raw), cfg=g.app_state, ref=JSON.parse(read('quorum-rc2.json'));
const archive=JSON.parse(read('explorador/bloques.json'));
assert.equal(ref.genesis_sha256,pin);
assert.equal(g.chain_id,archive.chain);
assert.equal(cfg.chain_id,g.chain_id);
assert.equal(ref.chain_id,g.chain_id);
assert.equal(g.validators.length,4);
assert.deepEqual(Object.values(cfg.initial_allocations),[1e14,1e14]);
assert.equal(cfg.initial_allocations[cfg.fee_treasury],1e14);
assert.equal(cfg.gas.native_azt.mxn_cents_per_azt,1000);
// El máximo rebasa el rango entero exacto de Number.
assert.match(raw.toString(),/"max_supply":\s*10100000000000000\s*,/);
for(const v of g.validators){
  const key=Buffer.from(v.pub_key.value,'base64');
  assert.equal(hash(key).slice(0,40).toUpperCase(),v.address);
  assert(cfg.validators.includes(key.toString('hex')));
  assert(cfg.reward_accounts[v.address]);
}
const enc=x=>Buffer.from(JSON.stringify(x));
function valid(key,data,sig){
  const der=Buffer.from('302a300506032b6570032100'+key,'hex');
  return verify(null,data,{key:der,format:'der',type:'spki'},Buffer.from(sig,'hex'));
}
let count=0,prev='';
for(const [i,b] of archive.blocks.entries()){
  assert.equal(b.header.height,String(i+1));
  assert.equal(b.header.chain_id,g.chain_id);
  assert.equal(b.header.last_block_id.hash,prev);
  assert.equal(await root(b.txs),b.header.data_hash);
  assert.equal(b.codes.length,b.txs.length);
  prev=b.id;
  for(const [j,tx] of b.txs.entries()){
    count++;
    assert.equal(await txid(tx),ref.tx);
    assert.equal(i+1,ref.payment_height);
    assert.equal(b.codes[j],0);
    const t=JSON.parse(Buffer.from(tx,'base64'));
    const {version,chain_id,sender,recipient,amount,nonce,additional_payments:extra,fee}=t;
    assert.equal(version,'azt-batch-1');
    assert.equal(chain_id,g.chain_id);
    assert.equal(nonce,0);
    assert.equal(fee.payer,sender);
    assert.equal(fee.reserve,0);
    assert.equal(fee.charge,35000000);
    assert.equal(new Set([recipient,...extra.map(x=>x.recipient)]).size,5);
    assert.deepEqual([amount,...extra.map(x=>x.amount)],Array(5).fill(1000*1e8));
    const bare=enc([version,chain_id,sender,recipient,amount,nonce,extra]);
    const signed=enc(['azt-gas-1',[...bare],fee.payer,fee.charge,0]);
    assert(valid(sender,signed,t.signature));
    assert(valid(fee.payer,enc(['azt-gas-sponsor-1',[...signed]]),fee.signature));
    assert(!valid(sender,enc(['azt-gas-1',[...bare],fee.payer,fee.charge+1,0]),t.signature));
  }
}
assert.equal(count,1);
assert.equal(prev,ref.block_hash);
assert.equal(archive.blocks.at(-1).header.app_hash.toLowerCase(),ref.app_hash);
assert.equal(ref.treasury_units,17500000);
assert.equal(ref.validator_units,17500000);
console.log('PASS',archive.blocks.length,'bloques, inclusión, firma del lote y autorización del gas.');
