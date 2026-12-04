"""Carga acotada con cuentas ficticias y reconciliación exacta en cuatro nodos."""
import tempfile,time,json,base64,hashlib,os
from pathlib import Path
from contextlib import ExitStack
from concurrent.futures import ThreadPoolExecutor
from urllib.request import Request,urlopen
from ensayo_lotes import address,sign_order,encode,Ed25519PrivateKey,UNIT
from ensayo_recompensas import GENESIS,BUDGET,PERIOD,key
from red import prepare,verify,load_json,save_json,run_node
base=Path.cwd()
comet=os.getenv("COMETBFT","cometbft")
adapter=os.getenv("AZT_ADAPTER",str(base/"abci/spike/target/release/azteca-abci-spike"))
if not __debug__: raise RuntimeError("Activa las aserciones")
os.umask(0o077)
def run():
    with tempfile.TemporaryDirectory(prefix="azt-carga-") as tmp, ExitStack() as stack:
        net=Path(tmp)/"red"
        m=prepare(net,comet,None,58220)
        homes=[net/n["home"] for n in m["nodes"]]
        eps=["http://127.0.0.1:"+str(n["rpc_port"]) for n in m["nodes"]]
        g=load_json(homes[0]/"config/genesis.json")
        owner=Ed25519PrivateKey.generate()
        payers=[Ed25519PrivateKey.generate() for _ in range(100)]
        dest=[key() for _ in range(5)]
        treasury=key()
        c=g["app_state"]
        c.update(max_supply=101000000*UNIT,initial_allocations={address(owner):1000000*UNIT,treasury:1000000*UNIT},
                 reward_accounts={v:key() for v in m["validators"]},fee_treasury=treasury,
                 gas=dict(charge=20,allocations={},native_azt=dict(mxn_cents_per_azt=1000)))
        raw=(json.dumps(g,indent=2)+"\n").encode()
        m["genesis_sha256"]=hashlib.sha256(raw).hexdigest()
        for n,home in zip(m["nodes"],homes):
            (home/"config/genesis.json").write_bytes(raw)
            save_json(home/"config/azteca-chain.json",c)
            n["genesis_sha256"]=m["genesis_sha256"]
            save_json(home/"azteca-node.json",n)
            stack.enter_context(run_node(home,comet,adapter))
        verify(m,eps,90)
        def get(ep,path,data=None):
            with urlopen(Request(ep+"/"+path,data,{"Content-Type":"application/json"}),timeout=30) as r:
                return json.load(r)["result"]
        def order(k,payments,fee):
            return encode(sign_order(m["chain_id"],k,k,payments,0,fee))
        def send(pair):
            i,tx=pair
            r=get(eps[i%4],"",encode(dict(id=1,jsonrpc="2.0",method="broadcast_tx_sync",
                                     params=dict(tx=base64.b64encode(tx).decode()))))
            assert int(r.get("code",0))==0 and r["hash"]==hashlib.sha256(tx).hexdigest().upper(),r
        def minheight():
            return min(int(get(e,"status")["sync_info"]["latest_block_height"]) for e in eps)
        def confirm(txs,start):
            pending=set(txs)
            assert len(txs)==len(pending)
            end=time.monotonic()+150
            h=start
            while pending or minheight()<h+2:
                if time.monotonic()>end: raise TimeoutError(len(pending))
                top=minheight()
                while pending and h<top:
                    h+=1
                    for tx in get(eps[0],f"block?height={h}")["block"]["data"]["txs"] or []:
                        pending.remove(base64.b64decode(tx))
                time.sleep(.15)
            return h
        funding=order(owner,[(address(p),1000*UNIT) for p in payers],7*UNIT)
        begin=minheight()
        send((0,funding))
        funded=confirm([funding],begin)
        fee=3500000
        txs=[order(p,[(d,100*UNIT) for d in dest],fee) for p in payers]
        start=minheight()
        t0=time.monotonic()
        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(send,enumerate(txs)))
        accepted=time.monotonic()-t0
        last=confirm(txs,start)
        elapsed=time.monotonic()-t0
        verify(m,eps,90)
        hashes=set()
        fees=7*UNIT+100*fee
        for home,ep in zip(homes,eps):
            p,=(home/"azteca-state").glob(f"snapshot-{last+1:020d}-*.json")
            s=load_json(p)
            hashes.add(s["app_hash"])
            hashes.add(get(ep,f"block?height={last+2}")["block"]["header"]["app_hash"].lower())
            st=s["ledger"]
            bal=st["balances"]
            assert bal[address(owner)]==900000*UNIT-7*UNIT and st["gas"]["collected"]==0
            assert all(bal[address(p)]==500*UNIT-fee and st["nonces"][address(p)]==1 for p in payers)
            assert all(bal[d]==10000*UNIT for d in dest)
            assert bal[treasury]==1000000*UNIT+fees//2
            assert sum(bal[a] for a in c["reward_accounts"].values())==last*BUDGET//PERIOD+fees//2
            assert sum(bal.values())==st["total_supply"]==GENESIS+last*BUDGET//PERIOD
        assert len(hashes)==1
        result=dict(result="PASS",chain_id=m["chain_id"],genesis_sha256=m["genesis_sha256"],
                    validators=4,hosts=1,senders=100,workers=8,batches=100,payments=500,
                    funding_height=funded,start_height=start,last_payment_height=last,verified_height=last+1,
                    admitted_seconds=round(accepted,3),including_settlement_seconds=round(elapsed,3),
                    funding_fee_units=7*UNIT,batch_fees_units=100*fee,treasury_units=fees//2,
                    validator_units=fees//2,app_hash=hashes.pop())
        save_json(base/"carga-rc2.json",result)
        print(json.dumps(result))
if __name__=="__main__": run()
