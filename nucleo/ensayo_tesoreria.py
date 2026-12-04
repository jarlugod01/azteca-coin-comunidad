"""Red local, tres identidades simuladas, dos relevos y cuatro nodos sin fondos reales."""
import base64, hashlib, json, os, subprocess, tempfile, time
from contextlib import ExitStack
from pathlib import Path
from urllib.request import Request,urlopen
from ensayo_lotes import Ed25519PrivateKey, address, sign_order, encode, UNIT
from ensayo_emision import query
from ensayo_recompensas import key
from red import load_json, save_json, prepare, run_node, verify

if not __debug__: raise RuntimeError("Activa las aserciones")
os.umask(0o077)
base=Path.cwd()
comet=os.getenv("COMETBFT","cometbft")
adapter=os.getenv("AZT_ADAPTER",str(base/"abci/spike/target/release/azteca-abci-spike"))
signer=os.getenv("AZT_SIGNER",str(base/"abci/spike/target/release/examples/vault_sign"))
def run():
    with tempfile.TemporaryDirectory(prefix="azt-tesoreria-") as tmp, ExitStack() as stack:
        work=Path(tmp)
        net=work/"red"
        m=prepare(net,comet,None,58320)
        eps=["http://127.0.0.1:"+str(n["rpc_port"]) for n in m["nodes"]]
        homes=[net/n["home"] for n in m["nodes"]]
        g=load_json(homes[0]/"config/genesis.json")
        def device(i):
            return work/f"device-{i}.key"
        keys=[subprocess.check_output([signer,"keygen","ml-dsa",device(i)],text=True).strip() for i in range(5)]
        sponsor=Ed25519PrivateKey.generate()
        old=Ed25519PrivateKey.generate()
        treasury=address(old)
        dest=key()
        gas=work/"gas.key"
        gas.write_text(sponsor.private_bytes_raw().hex())
        c=g["app_state"]
        c.update(max_supply=101000000*UNIT,initial_allocations={address(sponsor):1000000*UNIT,treasury:1000000*UNIT},
                 reward_accounts={v:key() for v in m["validators"]},fee_treasury=treasury,treasury_devices=keys[:3],
                 gas=dict(charge=20,allocations={},native_azt={}))
        raw=(json.dumps(g,indent=2)+"\n").encode()
        m["genesis_sha256"]=hashlib.sha256(raw).hexdigest()
        for n,home in zip(m["nodes"],homes):
            (home/"config/genesis.json").write_bytes(raw)
            save_json(home/"config/azteca-chain.json",c)
            n["genesis_sha256"]=m["genesis_sha256"]
            save_json(home/"azteca-node.json",n)
        def start():
            for home in homes:
                stack.enter_context(run_node(home,comet,adapter))
            verify(m,eps,120)
        start()
        def order(nonce,epoch,pair,devices,rotate=None):
            action=dict(action="treasury_pay",epoch=epoch,signers=pair)
            if rotate:
                slot,new=rotate
                action.update(action="treasury_rotate",slot=slot,new_key=keys[new])
            tx=dict(version="azt-vault-1",chain_id=m["chain_id"],sender=treasury,
                    recipient=treasury if rotate else dest,amount=0 if rotate else UNIT,nonce=nonce,
                    signature="",vault=dict(action=action,signatures=[]),
                    fee=dict(payer=address(sponsor),charge=20,reserve=0,signature=""))
            p=work/"tx.json"
            for alg,k in [("treasury",device(i)) for i in devices]+[("gas",gas)]:
                save_json(p,tx)
                tx=json.loads(subprocess.check_output([signer,"sign",alg,k,p],stderr=subprocess.PIPE))
            return tx
        rejected=[]
        def send(tx,label=None):
            encoded=json.dumps(tx,indent=1).encode() if label=='replay' else encode(tx)
            body=encode(dict(id=1,jsonrpc="2.0",method="broadcast_tx_sync",params=dict(tx=base64.b64encode(encoded).decode())))
            with urlopen(Request(eps[0],body,{"Content-Type":"application/json"}),timeout=15) as r:
                result=json.load(r)["result"]
            if label:
                assert int(result.get("code",0))!=0,(label,result)
                rejected.append(label)
                return
            assert int(result.get("code",0))==0,result
            deadline=time.monotonic()+60
            for ep in eps:
                while query(ep,"/balance",treasury)["nonce"]!=tx["nonce"]+1:
                    if time.monotonic()>deadline: raise TimeoutError(tx["nonce"])
                    time.sleep(.2)
        send(sign_order(m["chain_id"],old,sponsor,[(dest,UNIT)],0,20),"ordinary_key")
        send(sign_order(m["chain_id"],sponsor,old,[(dest,UNIT)],0,20),"treasury_as_gas_sponsor")
        send(sign_order(m["chain_id"],old,sponsor,[(dest,UNIT),(key(),UNIT)],0,40),"ordinary_batch")
        send(order(0,0,[0,1],[0]),"single")
        send(order(0,0,[0,1],[0,0]),"copied_key")
        send(order(0,0,[0,0],[0,0]),"duplicate_slot")
        send(order(0,0,[0,3],[0,1]),"unknown_slot")
        send(order(0,0,[0,1],[0,2]),"wrong_device")
        first=order(0,0,[0,1],[0,1])
        send(dict(first,amount=UNIT+1),"modified_amount")
        send(first)
        send(first,"replay")
        send(order(1,0,[0,2],[0,2]))
        send(order(2,0,[1,2],[1,2]))
        send(order(3,0,[0,2],[0,2],(1,3)),"missing_incoming_proof")
        send(order(3,0,[0,2],[0,2,4],(1,3)),"wrong_incoming_proof")
        send(order(3,0,[0,2],[0,2,0],(1,0)),"existing_device")
        send(order(3,0,[0,2],[0,2,3],(1,3)))
        send(order(4,1,[0,1],[0,1]),"retired_device")
        send(order(4,1,[0,1],[0,3,1],(2,1)),"recycled_device")
        send(order(4,1,[0,1],[0,3,4],(2,4)))
        stack.close()
        start()
        send(order(5,1,[0,1],[0,3]),"stale_epoch")
        send(order(5,2,[0,2],[0,2]),"retired_after_restart")
        send(order(5,2,[1,2],[3,4]))
        verify(m,eps,90)
        deadline=time.monotonic()+60
        for ep in eps:
            while query(ep,"/gas",treasury)["pending_fee_units"]!=0:
                if time.monotonic()>deadline: raise TimeoutError("gas")
                time.sleep(.2)
            state=query(ep,"/gas",treasury)["treasury_devices"]
            assert state["epoch"]==2 and state["keys"]==[keys[0],keys[3],keys[4]]
            assert query(ep,"/balance",dest)["balance_units"]==4*UNIT
            assert query(ep,"/balance",treasury)["balance_units"]==999996*UNIT+60
            assert query(ep,"/balance",address(sponsor))["balance_units"]==1000000*UNIT-120
        result=dict(result="PASS",chain_id=m["chain_id"],genesis_sha256=m["genesis_sha256"],
                    validators=4,physical_signing_hosts=1,simulated_devices=3,threshold=2,
                    pairs=["01","02","12"],rotations=2,post_restart_payment=True,negative_cases=rejected,
                    payments=4,treasury_fee_income_units=60)
        save_json(base/"resultado-tesoreria.json",result)
        print(json.dumps(result))
if __name__=="__main__": run()
