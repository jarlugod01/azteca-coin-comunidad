"""Compara abonos persistidos con firmas de bloques históricos, caída y reincorporación."""
import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import tempfile
import time
from urllib.request import urlopen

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

    with ExitStack() as stack:
        def start(i):
            return run_node(homes[i], str(args.comet), str(args.adapter))
        for i in range(3):
            stack.enter_context(start(i))
        with start(3):
            verify(manifest,endpoints,90)
            wait_height(5)
        stopped = tip()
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
            parts = {v: divmod(reward*powers[v],weight) for v in voters}
            extra = reward - sum(q for q,_ in parts.values())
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
            assert state["app_hash"].lower() == expected_hash
            assert state["ledger"]["balances"] == balances and state["ledger"]["total_supply"] == supply
        report = dict(result="PASS",chain_id=manifest["chain_id"],height=height,rewarded_blocks=height-1,
                      genesis_units=GENESIS,issued_reward_units=supply-GENESIS,supply_units=supply,
                      validators=4,verified_snapshots=4,offline_blocks_checked=offline_skipped,
                      signed_again=resumed,app_hash=expected_hash,voting_power=sorted(powers.values()))
        save_json(args.output,report)
        print(json.dumps(report))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for name in ("comet","adapter","output"):
        cli.add_argument("--"+name,type=Path,required=True)
    cli.add_argument("--port",type=int,default=55020)
    run(cli.parse_args())
