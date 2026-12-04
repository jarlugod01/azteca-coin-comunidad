"""Compara abonos persistidos con firmas de bloques históricos, caída y reincorporación."""
import argparse
import base64
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import tempfile
import time
from urllib.request import Request, urlopen

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from red import load_json, prepare, run_node, save_json, verify


UNIT = 100_000_000
GENESIS = 2_000_000 * UNIT
POOL = 99_000_000 * UNIT
# Presupuesto del primer periodo según la regla publicada de reducción gradual.
PERIOD = 262_800
BUDGET = POOL - POOL * 996396367160814629 // 10**18


def key():
    return Ed25519PrivateKey.generate().public_key().public_bytes_raw().hex()


def run(args):
    network = Path(tempfile.mkdtemp(prefix="azt-premios-red-")) / "red"
    manifest = prepare(network, str(args.comet), None, args.port)
    homes = [network / node["home"] for node in manifest["nodes"]]
    endpoints = [f"http://127.0.0.1:{node['rpc_port']}" for node in manifest["nodes"]]
    genesis = load_json(homes[0] / "config/genesis.json")
    powers = {load_json(home/"config/priv_validator_key.json")["address"]: 4-i
              for i, home in enumerate(homes)}
    for v in genesis["validators"]:
        v["power"] = str(powers[v["address"]])
    accounts = {v: key() for v in powers}
    initial = {key(): 1_000_000 * UNIT, key(): 1_000_000 * UNIT}
    genesis["app_state"].update(max_supply=101_000_000*UNIT, reward_accounts=accounts,
                                initial_allocations=initial)
    if args.reparto:
        from ensayo_lotes import address, sign_order
        payer = Ed25519PrivateKey.generate()
        treasury, recipient = key(), key()
        initial = {address(payer): 1_000_000 * UNIT, treasury: 1_000_000 * UNIT}
        genesis["app_state"].update(initial_allocations=initial, fee_treasury=treasury,
                                    gas=dict(charge=21, allocations={}, native_azt={}))
    encoded = (json.dumps(genesis, indent=2) + "\n").encode()
    manifest["genesis_sha256"] = hashlib.sha256(encoded).hexdigest()
    for home, node in zip(homes, manifest["nodes"]):
        (home/"config/genesis.json").write_bytes(encoded)
        save_json(home/"config/azteca-chain.json", genesis["app_state"])
        node["genesis_sha256"] = manifest["genesis_sha256"]
        save_json(home/"azteca-node.json", node)
    save_json(network/"red.json", manifest)
    offline = load_json(homes[3]/"config/priv_validator_key.json")["address"]
    if powers[offline] * 3 >= sum(powers.values()):
        raise ValueError("El nodo de ensayo elegido debe permitir quórum durante la caída")

    def read(path):
        with urlopen(endpoints[0] + path, timeout=4) as r:
            return json.load(r)["result"]

    def tip():
        return int(read("/status")["sync_info"]["latest_block_height"])

    def wait_height(target):
        deadline = time.monotonic() + 90
        while tip() < target:
            if time.monotonic() > deadline:
                raise TimeoutError("La red no confirmó más bloques")
            time.sleep(.3)

    fee_heights = []
    def pay(nonce):
        body = sign_order(manifest["chain_id"], payer, payer, [(recipient, 100)], nonce, 21)
        raw = json.dumps(body, separators=(",", ":")).encode()
        data = dict(id=1,jsonrpc="2.0",method="broadcast_tx_sync",
                    params=dict(tx=base64.b64encode(raw).decode()))
        start_height = tip()
        with urlopen(Request(endpoints[0],json.dumps(data).encode(),{"Content-Type":"application/json"})) as response:
            result = json.load(response)["result"]
        assert int(result.get("code",0)) == 0, result
        for h in range(start_height+1,start_height+16):
            wait_height(h)
            txs = read(f"/block?height={h}")["block"]["data"]["txs"] or []
            if any(json.loads(base64.b64decode(tx)) == body for tx in txs):
                fee_heights.append(h)
                return
        raise AssertionError("Falta el pago confirmado")

    with ExitStack() as stack:
        def start(i):
            return run_node(homes[i], str(args.comet), str(args.adapter))
        for i in range(3):
            stack.enter_context(start(i))
        with start(3):
            verify(manifest,endpoints,90)
            wait_height(5)
            if args.reparto:
                pay(0)
                wait_height(fee_heights[-1]+1)
        stopped = tip()
        if args.reparto:
            wait_height(stopped+2)
            pay(1)
        wait_height(stopped + 6)
        restarting = tip()
        stack.enter_context(start(3))
        verify(manifest,endpoints,90)
        wait_height(tip()+5)
        height = tip()-1
        wait_height(height+1)
        verify(manifest,endpoints,90)
        balances = dict(initial)
        offline_skipped = resumed = 0
        fee_to_validators = fee_to_treasury = 0
        for h in range(2,height+1):
            signatures = read(f"/block?height={h}")["block"]["last_commit"]["signatures"]
            voters = [s["validator_address"] for s in signatures if int(s["block_id_flag"]) == 2]
            if stopped+2 <= h <= restarting:
                assert offline not in voters
                offline_skipped += 1
            if h > restarting+1 and offline in voters:
                resumed += 1
            reward = (h-1)*BUDGET//PERIOD - (h-2)*BUDGET//PERIOD
            weight = sum(powers[v] for v in voters)
            pools = [reward]
            if h-1 in fee_heights:
                pos = fee_heights.index(h-1)
                treasury_part = 11 if pos == 0 else 10
                balances[treasury] += treasury_part
                fee_to_treasury += treasury_part
                fee_to_validators += 21-treasury_part
                pools.append(21-treasury_part)
                balances[address(payer)] -= 121
                balances[recipient] = balances.get(recipient,0) + 100
            for pool in pools:
                parts = {v: divmod(pool*powers[v],weight) for v in voters}
                extra = pool - sum(q for q,_ in parts.values())
                for j,v in enumerate(sorted(voters,key=lambda v:(-parts[v][1],v))):
                    addr = accounts[v]
                    balances[addr] = balances.get(addr,0) + parts[v][0] + int(j<extra)
        assert offline_skipped and resumed
        supply = GENESIS + (height-1)*BUDGET//PERIOD
        assert sum(balances.values()) == supply
        expected_hash = read(f"/block?height={height+1}")["block"]["header"]["app_hash"].lower()
        for home in homes:
            [snapshot] = (home/"azteca-state").glob(f"snapshot-{height:020d}-*.json")
            state = load_json(snapshot)
            if args.reparto:
                for index, paid_height in enumerate(fee_heights):
                    prior = load_json(next((home/"azteca-state").glob(f"snapshot-{paid_height:020d}-*.json")))["ledger"]
                    after = load_json(next((home/"azteca-state").glob(f"snapshot-{paid_height+1:020d}-*.json")))["ledger"]
                    assert prior["gas"]["collected"] == 21 and after["gas"]["collected"] == 0
                    assert after["balances"][treasury] - prior["balances"][treasury] == (11 if index == 0 else 10)
                assert fee_to_treasury == fee_to_validators == 21
            assert state["app_hash"].lower() == expected_hash
            assert state["ledger"]["balances"] == balances and state["ledger"]["total_supply"] == supply
        report = dict(result="PASS",chain_id=manifest["chain_id"],height=height,rewarded_blocks=height-1,
                      genesis_units=GENESIS,issued_reward_units=supply-GENESIS,supply_units=supply,
                      validators=4,verified_snapshots=4,offline_blocks_checked=offline_skipped,
                      signed_again=resumed,app_hash=expected_hash,voting_power=sorted(powers.values()))
        if args.reparto:
            report.update(fee_units_collected=42, treasury_fee_units=fee_to_treasury,
                          validator_fee_units=fee_to_validators, fee_block_heights=fee_heights)
        save_json(args.output,report)
        print(json.dumps(report))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for name in ("comet","adapter","output"):
        cli.add_argument("--"+name,type=Path,required=True)
    cli.add_argument("--port",type=int,default=55020)
    cli.add_argument("--reparto", action="store_true", help="Comprueba las comisiones 50/50 con dos pagos impares")
    run(cli.parse_args())
