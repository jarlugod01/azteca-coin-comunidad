"""Prueba local con cuatro validadores, cotizaciones fijas y claves efímeras."""
import argparse
import base64
from contextlib import ExitStack
from hashlib import sha256
import json
from pathlib import Path
import tempfile
import subprocess
import sys
import time
from urllib.request import Request, urlopen

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from ensayo_emision import query, UNIT
from red import load_json, prepare, run_node, save_json, verify


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def address(key):
    return key.public_key().public_bytes_raw().hex()


def sign_order(chain, key, payer, payments, nonce, charge):
    recipient, amount = payments[0]
    extra = [dict(recipient=r, amount=n) for r, n in payments[1:]]
    version = "azt-batch-1" if extra else "azteca-0.2"
    body = dict(version=version, chain_id=chain, sender=address(key),
                recipient=recipient, amount=amount, nonce=nonce)
    bare = encode([version, chain, address(key), recipient, amount, nonce, extra]) if extra else encode(body)
    signed = encode(["azt-gas-1", list(bare), address(payer), charge, 0])
    body["signature"] = key.sign(signed).hex()
    body["fee"] = dict(payer=address(payer), charge=charge, reserve=0,
                       signature=payer.sign(encode(["azt-gas-sponsor-1", list(signed)])).hex())
    if extra:
        body["additional_payments"] = extra
    return body


def run(args):
    owner, payer = (Ed25519PrivateKey.generate() for _ in range(2))
    receivers = [address(Ed25519PrivateKey.generate()) for _ in range(5)]
    with tempfile.TemporaryDirectory(prefix="azt-lotes-red-") as folder, ExitStack() as stack:
        network = Path(folder) / "red"
        manifest = prepare(network, str(args.comet), None, args.port)
        genesis = load_json(network / "node0/config/genesis.json")
        config = genesis["app_state"]
        start = 50000 * UNIT
        rates = dict(mxn_cents_per_azt=100, gas_units_per_mxn_cent=2)
        config.update(initial_allocations={address(owner): start},
                      gas=dict(charge=2, allocations={address(payer): 100000}, transfer_rates=rates))
        native = args.moneda != "anterior"
        startup = args.moneda == "azt-arranque"
        if native:
            payer = owner
            config["gas"] = dict(charge=20, allocations={},
                                 native_azt=dict(mxn_cents_per_azt=None if startup else 1000))
        # Native quote fixture: 1 AZT = 10 MXN; launch fixture: 20 atomic units per destination.
        batch_fee = 70 if startup else (35 * UNIT // 100 if native else 70)
        four_fee = 80 if startup else (4 * UNIT // 100 if native else 80)
        single_fee = 20 if startup else (UNIT // 100 if native else 20)
        encoded = (json.dumps(genesis, indent=2) + "\n").encode()
        manifest["genesis_sha256"] = sha256(encoded).hexdigest()
        endpoints = []
        for node in manifest["nodes"]:
            home = network / node["home"]
            (home / "config/genesis.json").write_bytes(encoded)
            save_json(home / "config/azteca-chain.json", config)
            node["genesis_sha256"] = manifest["genesis_sha256"]
            save_json(home / "azteca-node.json", node)
            endpoints.append(f"http://127.0.0.1:{node['rpc_port']}")
        save_json(network / "red.json", manifest)
        for node in manifest["nodes"]:
            stack.enter_context(run_node(network / node["home"], str(args.comet), str(args.adapter)))
        verify(manifest, endpoints, 90)

        def order(payments, charge, nonce=0):
            return sign_order(manifest["chain_id"], owner, payer, payments, nonce, charge)

        def send(body, valid, indent=None):
            raw = json.dumps(body, indent=indent).encode()
            call = dict(jsonrpc="2.0", id=1, method="broadcast_tx_sync",
                        params=dict(tx=base64.b64encode(raw).decode()))
            with urlopen(Request(endpoints[0], encode(call), {"Content-Type": "application/json"}), timeout=10) as reply:
                result = json.load(reply)["result"]
            if (int(result.get("code", 0)) == 0) != valid:
                raise AssertionError(result)

        def balances(nonce, expected, collected):
            deadline = time.monotonic() + 40
            for endpoint in endpoints:
                while query(endpoint, "/balance", address(owner))["nonce"] != nonce:
                    if time.monotonic() > deadline:
                        raise TimeoutError("Falta confirmar el lote")
                    time.sleep(0.2)
                assert query(endpoint, "/balance", address(owner))["balance_units"] == start - sum(expected) - (collected if native else 0)
                for recipient, units in zip(receivers, expected):
                    assert query(endpoint, "/balance", recipient)["balance_units"] == units
                gas = query(endpoint, "/gas", address(payer))
                if native:
                    assert gas["asset"] == "AZT" and gas["collected"] == collected
                    assert gas["balance"] == start - sum(expected) - collected
                    assert gas["mxn_cents_per_azt"] == config["gas"]["native_azt"]["mxn_cents_per_azt"]
                    continue
                assert (gas["balance"], gas["collected"], gas["transfer_rates"]) == (100000-collected, collected, rates)

        payments = [(r, 1000 * UNIT) for r in receivers]
        batch = order(payments, batch_fee)
        tampered = json.loads(json.dumps(batch))
        tampered["additional_payments"][-1]["amount"] -= 1
        send(tampered, False)
        send(order(payments, 50 if startup else (25 * UNIT if native else 5000)), False)
        send(order(payments[:4], 4000), False)
        send(order(payments[:4] + [payments[0]], 5000), False)
        send(order(payments[:4] + [(address(owner), UNIT)], 5000), False)
        send(order(payments[:4] + [(receivers[4], 0)], 5000), False)
        # Correct fee and sufficient gas, but combined AZT exceeds the owner's balance.
        tiny = [(r, 1) for r in receivers]
        oversized_fee = 70 if startup else (378 * UNIT // 1000 if native else 756)
        send(order(tiny[:4] + [(receivers[4], start)], oversized_fee), False)
        if native:
            # Principal alone fits exactly. Principal plus its legitimate fee does not.
            send(order([(receivers[0], start)], 20 if startup else UNIT // 2), False)
        balances(0, [0]*5, 0)
        def via_wallet(outputs, fee, confirmation):
            from cartera_pagos import azt
            key = Path(folder) / "titular-ensayo.key"
            key.write_text(owner.private_bytes_raw().hex())
            command = [sys.executable, str(Path(__file__).with_name("cartera_pagos.py")),
                       "--endpoint", endpoints[0], "--red", manifest["chain_id"], "--origen", address(owner),
                       "--firmador", str(args.firmador.resolve())]
            for dest, units in outputs:
                command.extend(["--pago", dest, azt(units)])
            command.extend(["--solo-consulta"] if confirmation is None else ["--clave", str(key)])
            result = subprocess.run(command, input=(confirmation or "") + "\n", capture_output=True, text=True,
                                    check=True, timeout=110)
            assert f"Comisión: {azt(fee)} AZT\n" in result.stdout
            assert f"Total: {azt(sum(n for _, n in outputs) + fee)} AZT\n" in result.stdout
            assert ("Pago confirmado en bloque" in result.stdout) == (confirmation == "ENVIAR")
            assert ("Descuento por lote aplicado: 30 %" in result.stdout) == (len(set(r for r, _ in outputs)) >= 5)
        if args.firmador:
            if not native:
                raise ValueError("La cartera requiere gas en AZT")
            via_wallet(payments, batch_fee, None)
            via_wallet(payments, batch_fee, "CANCELAR")
            balances(0, [0]*5, 0)
            via_wallet(payments, batch_fee, "ENVIAR")
        else:
            send(batch, True)
        balances(1, [1000*UNIT]*5, batch_fee)
        send(batch, False, indent=1)
        # Four distinct tiny payments pay the full per-recipient minimum.
        send(order(tiny[:4], four_fee, 1), True)
        balances(2, [1000*UNIT+1]*4 + [1000*UNIT], batch_fee + four_fee)
        if args.firmador:
            via_wallet(tiny[:1], single_fee, "ENVIAR")
        else:
            send(order(tiny[:1], single_fee, 2), True)
        balances(3, [1000*UNIT+2] + [1000*UNIT+1]*3 + [1000*UNIT], batch_fee + four_fee + single_fee)
        verify(manifest, endpoints, 90)
        print(f"PASS. {args.moneda}: tres órdenes confirmadas, cuatro saldos coincidentes; "
              f"comisiones en unidades mínimas: {batch_fee + four_fee + single_fee}.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("comet", "adapter"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--port", type=int, default=53420)
    parser.add_argument("--moneda", choices=("anterior", "azt", "azt-arranque"), default="azt")
    parser.add_argument("--firmador", type=Path, help="Prueba la cartera de terminal con la clave efímera del ensayo")
    run(parser.parse_args())
