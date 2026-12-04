"""Casos de regresión para la revisión del perfil de cuatro validadores."""
from revisar_genesis import inspect, hashlib, json, Path
from copy import deepcopy
import unittest

raw=(Path(__file__).parent/"RC2-ensayo/genesis-ensayo-rc2.json").read_bytes()
g=json.loads(raw)
t=g["app_state"]["fee_treasury"]
f,=set(g["app_state"]["initial_allocations"])-{t}
pin="84e4336c9b306fa0f9aa613ca7ae18b0f292bc1b950cffd6cbd141c71cdf6317"

class Genesis(unittest.TestCase):
    def test_reference(self):
        inspect(raw,pin,f,t,g["chain_id"],True)
    def test_wrong_network(self):
        with self.assertRaises(ValueError): inspect(raw,pin,f,t,g["chain_id"])
    def test_wrong_roles(self):
        with self.assertRaises(ValueError): inspect(raw,pin,t,f,g["chain_id"],True)
    def test_bad_pin(self):
        with self.assertRaises(ValueError): inspect(raw+b" ",pin,f,t,g["chain_id"],True)
    def test_duplicates(self):
        altered=raw.replace(b'"app_state":',b'"app_state":{}, "app_state":',1)
        with self.assertRaises(ValueError): inspect(altered,hashlib.sha256(altered).hexdigest(),f,t,g["chain_id"],True)
    def test_changes(self):
        for field in ("supply","gas","legacy","reward","alloc","power","key","fee","repeat","missing"):
            with self.subTest(field=field):
                test=deepcopy(g)
                c=test["app_state"]
                v=test["validators"][0]
                if field=="supply": c["max_supply"]+=1
                if field=="gas": c["gas"]["charge"]=0
                if field=="legacy": c["allow_legacy_transactions"]=True
                if field=="reward": c["reward_accounts"][v["address"]]=t
                if field=="alloc": c["initial_allocations"][t]-=1
                if field=="power": v["power"]="2"
                if field=="key": v["address"]="0"*40
                if field=="fee": c["fee_treasury"]=f
                if field=="repeat": test["validators"][1]=v
                if field=="missing": c["reward_accounts"].pop(v["address"])
                data=json.dumps(test).encode()
                with self.assertRaises(ValueError): inspect(data,hashlib.sha256(data).hexdigest(),f,t,g["chain_id"],True)
    def test_devices(self):
        # Synthetic encodings for structural tests only.
        trial=deepcopy(g)
        devices=[x*1312 for x in ("ab","bc","cd")]
        hashes=[hashlib.sha256(k.encode()).hexdigest() for k in devices]
        def check(keys,pins):
            trial["app_state"]["treasury_devices"]=keys
            data=json.dumps(trial).encode()
            inspect(data,hashlib.sha256(data).hexdigest(),f,t,g["chain_id"],True,None,pins)
        check(devices,hashes)
        for keys,pins in [(devices,None),(devices,hashes[::-1]),(devices[:2],hashes),
                          ([devices[0]]*3,[hashes[0]]*3),(["00"*1312]+devices[1:],hashes)]:
            with self.assertRaises(ValueError): check(keys,pins)
    def test_relabelled(self):
        test=deepcopy(g)
        c=test["app_state"]
        test["chain_id"]=c["chain_id"]="azteca-candidato"
        c["treasury_devices"]=[x*1312 for x in ("ab","bc","cd")]
        pins=[hashlib.sha256(k.encode()).hexdigest() for k in c["treasury_devices"]]
        for native in ({"mxn_cents_per_azt":1000},{}):
            c["gas"]["native_azt"]=native
            data=json.dumps(test).encode()
            with self.assertRaises(ValueError): inspect(data,hashlib.sha256(data).hexdigest(),f,t,c["chain_id"],False,20,pins)

if __name__=="__main__": unittest.main()
