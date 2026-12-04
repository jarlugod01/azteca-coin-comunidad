export const hex = bytes => Array.from(bytes, n=>n.toString(16).padStart(2,'0')).join('').toUpperCase();
export const raw = tx => Uint8Array.from(atob(tx), c=>c.charCodeAt(0));
export const digest = async bytes => new Uint8Array(await crypto.subtle.digest('SHA-256',bytes));
export const txid = async tx => hex(await digest(raw(tx)));
export async function root(txs) {
  const hashes = await Promise.all(txs.map(async tx=>digest(Uint8Array.of(0,...await digest(raw(tx))))));
  async function subtree(start,end) {
    if(end-start===1) return hashes[start];
    let split=1;
    while(split*2<end-start) split*=2;
    const [left,right]=await Promise.all([subtree(start,start+split),subtree(start+split,end)]);
    return digest(Uint8Array.of(1,...left,...right));
  }
  return hex(await (hashes.length?subtree(0,hashes.length):digest(new Uint8Array())));
}
