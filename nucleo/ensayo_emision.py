"""Contrasta el calendario Rust y una curva decimal independiente con cuatro nodos de ensayo."""
import argparse
import base64
import csv
from hashlib import sha256
from contextlib import ExitStack
from decimal import Decimal, localcontext
import json
from pathlib import Path
import tempfile
from urllib.request import Request, urlopen

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from red import load_json, prepare, run_node, save_json, verify

UNIT = 100_000_000
CAP = 101_000_000 * UNIT
POOL = 99_000_000 * UNIT
PERIOD = 262_800


def query(endpoint, path, value):
    args = dict(path=path, data=str(value).encode().hex(), prove=False)
    request = Request(endpoint, json.dumps(dict(jsonrpc="2.0", id=1, method="abci_query",
                                                 params=args)).encode(), {"Content-Type": "application/json"})
    with urlopen(request, timeout=10) as reply:
        response = json.load(reply)["result"]["response"]
    if int(response.get("code", 0)):
        raise RuntimeError(response)
    return json.loads(base64.b64decode(response["value"]))


def run(args):
    with args.annual.open() as csv_file:
        rows = list(csv.DictReader(csv_file))
    if [int(r["year"]) for r in rows] != list(range(201)):
        raise ValueError("Faltan años de simulación")
    expected = {}
    with localcontext() as ctx:
        ctx.prec = 80
        for row in rows:
            year, height, supply, remaining = (int(row[k]) for k in
                                              ("year", "blocks", "supply_units", "remaining_units"))
            ideal = Decimal(CAP) - Decimal(POOL) * Decimal(2) ** (-Decimal(year) / 16)
            if height != year * 12 * PERIOD or supply + remaining != CAP or abs(ideal - supply) > 2:
                raise ValueError(f"Diferencia frente a la curva de referencia en el año {year}")
            expected[height] = supply
    work = Path(tempfile.mkdtemp(prefix="azt-emision-red-"))
    network = work / "red"
    manifest = prepare(network, str(args.comet), None, args.port)
    accounts = {role: Ed25519PrivateKey.generate().public_key().public_bytes_raw().hex()
                for role in ("fundador", "tesoreria")}
    if len(set(accounts.values())) != 2:
        raise RuntimeError("Se requieren dos cuentas distintas")
    genesis = load_json(network / "node0/config/genesis.json")
    config = genesis["app_state"]
    config["max_supply"] = CAP
    config["initial_allocations"] = {address: 1_000_000 * UNIT for address in accounts.values()}
    encoded = (json.dumps(genesis, indent=2) + "\n").encode()
    manifest["genesis_sha256"] = sha256(encoded).hexdigest()
    for node in manifest["nodes"]:
        home = network / node["home"]
        (home / "config/genesis.json").write_bytes(encoded)
        save_json(home / "config/azteca-chain.json", config)
        node["genesis_sha256"] = manifest["genesis_sha256"]
        save_json(home / "azteca-node.json", node)
    save_json(network / "red.json", manifest)
    endpoints = [f"http://127.0.0.1:{n['rpc_port']}" for n in manifest["nodes"]]
    era = 192 * PERIOD
    probes = sorted(set(expected) | {1, PERIOD-1, PERIOD, PERIOD+1, era-1, era+1, 2**64-1})
    with ExitStack() as stack:
        for node in manifest["nodes"]:
            stack.enter_context(run_node(network / node["home"], str(args.comet), str(args.adapter)))
        verify(manifest, endpoints, 90)
        for endpoint in endpoints:
            for address in accounts.values():
                if query(endpoint, "/balance", address)["balance_units"] != 1_000_000 * UNIT:
                    raise ValueError("Saldo inicial incorrecto")
        for height in probes:
            replies = [query(endpoint, "/simular_emision", height) for endpoint in endpoints]
            result = replies[0]
            if not all(entry == result for entry in replies) or result["height"] != height or not result["simulation"]:
                raise ValueError(f"Resultados distintos en la altura {height}")
            if height in expected and result["supply_units"] != expected[height]:
                raise ValueError(f"El nodo difiere del simulador en {height}")
            if height == 2**64-1 and (result["supply_units"], result["reward_units"]) != (CAP, 0):
                raise ValueError("El límite final difiere")
    chosen = [0, 16, 32, 64, 160, 200]
    report = dict(result="PASS", mode="projection_only", validators=4, chain_id=manifest["chain_id"],
                  years=200, simulated_blocks=200*12*PERIOD, heights_compared=len(probes),
                  test_genesis_sha256=manifest["genesis_sha256"],
                  initial_azt_by_role={role:1_000_000 for role in accounts},
                  unit_decimals=8, target_block_seconds=10,
                  annual_supply_units={year: expected[year*12*PERIOD] for year in chosen})
    args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for arg in ("comet", "adapter", "annual", "output"):
        cli.add_argument("--" + arg, type=Path, required=True)
    cli.add_argument("--port", type=int, default=51420)
    run(cli.parse_args())

