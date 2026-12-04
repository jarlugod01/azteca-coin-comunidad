"""Revisión estructural sin conexión. No firma, inicia ni autoriza una red."""
import argparse, base64, hashlib, json, re
from pathlib import Path

def unique(items):
    d = {}
    for k,v in items:
        if k in d:
            raise ValueError("Campo JSON duplicado")
        d[k]=v
    return d

def require(ok,msg):
    if not ok:
        raise ValueError(msg)

def inspect(raw,expected_hash,founder,treasury,chain,lab=False,base_fee=None,device_hashes=None):
    require(hashlib.sha256(raw).hexdigest()==expected_hash,"Huella distinta de la acordada")
    g=json.loads(raw,object_pairs_hook=unique)
    c=g["app_state"]
    require(g["chain_id"]==c["chain_id"]==chain and re.fullmatch(r"[a-zA-Z0-9_-]{1,50}",chain),"Red inesperada")
    require(bool(chain.startswith("azt-linux-prueba-"))==lab,"Red de ensayo en perfil incorrecto")
    require(c["allow_legacy_transactions"] is False,"Transacciones antiguas habilitadas")
    require(type(c["max_supply"]) is int and c["max_supply"]==10_100_000_000_000_000,"Tope incorrecto")
    alloc=c["initial_allocations"]
    require(founder!=treasury and alloc=={founder:10**14,treasury:10**14}
            and all(type(n) is int for n in alloc.values()),"Asignaciones incorrectas")
    require(c["fee_treasury"]==treasury,"Destino de comisiones incorrecto")
    gas=c["gas"]
    require(gas["allocations"]=={} and "transfer_rates" not in gas and type(gas["charge"]) is int
            and 0<gas["charge"]<2**64 and isinstance(gas["native_azt"],dict),"Configuración de gas incorrecta")
    if not lab or "treasury_devices" in c:
        devices=c.get("treasury_devices")
        require(isinstance(devices,list) and len(devices)==3
                and all(isinstance(k,str) and re.fullmatch("[0-9a-f]{2624}",k)
                        and k!="0"*2624 for k in devices)
                and len(set(devices))==3,"Se requieren tres claves públicas ML-DSA-44 diferentes")
        hashes=[hashlib.sha256(k.encode("ascii")).hexdigest() for k in devices]
        require(hashes==device_hashes,"Las huellas de los dispositivos no coinciden en el orden acordado")
    if not lab:
        require(gas["native_azt"]=={} and type(base_fee) is int and base_fee==gas["charge"],
                "Falta una tarifa de arranque explícita o existe una cotización fija")
    ids=set()
    keys=set()
    for v in g["validators"]:
        pk=v["pub_key"]
        b=base64.b64decode(pk["value"],validate=True)
        ident=hashlib.sha256(b).hexdigest()[:40].upper()
        require(pk["type"]=="tendermint/PubKeyEd25519" and len(b)==32 and ident==v["address"]
                and ident not in ids and v["power"]=="1","Identidad o peso de consenso incorrecto")
        ids.add(ident)
        keys.add(b.hex())
    rewards=c["reward_accounts"]
    require(len(ids)==4 and sorted(keys)==sorted(c["validators"]) and ids==set(rewards),
            "El perfil de cuatro validadores no coincide")
    accounts=list(alloc)+list(rewards.values())+list(keys)
    require(len(set(accounts))==len(accounts) and all(re.fullmatch("[0-9a-f]{64}",x)
            and x not in ("00"*32,"01"+"00"*31) for x in accounts),"Cuenta repetida o inválida")
    if not lab:
        trial=json.loads((Path(__file__).parent/"RC2-ensayo/genesis-ensayo-rc2.json").read_bytes())["app_state"]
        forbidden=set(trial["validators"]+list(trial["initial_allocations"])+list(trial["reward_accounts"].values()))
        require(not forbidden.intersection(accounts),"Cuenta de RC2 reutilizada")
    return "Estructura comprobada. No acredita custodia, control de claves ni autorización de lanzamiento."

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("archivo",type=Path)
    for field in ("sha256","fundador","tesoreria","red"):
        cli.add_argument("--"+field,required=True)
    cli.add_argument("--ensayo",action="store_true")
    cli.add_argument("--base",type=int)
    cli.add_argument("--huellas",nargs=3,help="SHA-256 del texto hexadecimal minúsculo de cada clave pública, en orden")
    a=cli.parse_args()
    try:
        print(inspect(a.archivo.read_bytes(),a.sha256,a.fundador,a.tesoreria,a.red,a.ensayo,a.base,a.huellas))
    except (OSError,KeyError,TypeError,ValueError,AttributeError) as e:
        cli.exit(1,"Revisión rechazada: "+str(e)+"\n")
