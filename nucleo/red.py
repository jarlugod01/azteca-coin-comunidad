"""Prepara y verifica una red Azteca de cuatro validadores con CometBFT 0.39.0."""

import argparse
import base64
from contextlib import contextmanager
from hashlib import sha256
from ipaddress import IPv4Address, IPv4Network
import json
import os
from pathlib import Path
import re
import secrets
import signal
import socket
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
from urllib.request import ProxyHandler, build_opener


COMET_VERSION = "0.39.0"
LAN_RANGES = tuple(map(IPv4Network, ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")))


def load_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def save_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8", newline="\n")


def comet_version(binary):
    result = subprocess.check_output([binary, "version"], text=True).strip().removeprefix("v")
    if result != COMET_VERSION:
        raise ValueError(f"Se requiere CometBFT {COMET_VERSION}. Versión encontrada: {result}.")
    return result


def private_hosts(values, count):
    addresses = list(map(IPv4Address, values))
    if len(addresses) != count or len(set(addresses)) != count or not all(
        any(address in network for network in LAN_RANGES) for address in addresses
    ):
        raise ValueError(f"Indica {count} IP privadas distintas de la LAN, una por equipo.")
    return list(map(str, addresses))


def configure_toml(path, values):
    records = path.read_text(encoding="utf-8").splitlines()
    remaining = dict(values)
    section = ""
    for index, line in enumerate(records):
        line = line.strip()
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1]
        elif "=" in line and not line.startswith("#"):
            key = line.partition("=")[0].strip()
            if (section, key) in remaining:
                records[index] = f"{key} = {json.dumps(remaining.pop((section, key)))}"
    if remaining:
        raise ValueError(f"Faltan campos esperados en config.toml: {list(remaining)}")
    path.write_text("\n".join(records) + "\n", encoding="utf-8", newline="\n")


def prepare(output, binary, hosts, base_port=None, two_hosts=None):
    if output.exists():
        raise FileExistsError(f"Ya existe {output}. Elige una carpeta nueva para este génesis.")
    local = hosts is None and two_hosts is None
    separate_ports = local or two_hosts is not None
    if local:
        addresses = ["127.0.0.1"] * 4
    elif two_hosts is not None:
        first, second = private_hosts(two_hosts, 2)
        addresses = [first, first, second, second]
    else:
        addresses = private_hosts(hosts, 4)
    port = base_port if base_port is not None else (36656 if separate_ports else 26656)
    if not 1024 <= port <= 65535 - (11 if separate_ports else 2):
        raise ValueError("El puerto base está fuera del rango admitido.")
    version = comet_version(binary)
    output = output.resolve()
    with tempfile.TemporaryDirectory(prefix="azt-comet-cli-") as temporary:
        subprocess.run(
            [binary, "--home", temporary, "testnet", "--v", "4", "--n", "0",
             "--o", str(output), "--starting-ip-address", "127.0.0.1", "--p2p-port", str(port)],
            check=True,
        )

    homes = [output / f"node{index}" for index in range(4)]
    node_ids = [
        subprocess.check_output([binary, "--home", str(home), "show-node-id"], text=True).strip()
        for home in homes
    ]
    if len(set(node_ids)) != 4 or not all(re.fullmatch(r"[0-9a-f]{40}", value) for value in node_ids):
        raise ValueError("CometBFT no generó cuatro identidades P2P distintas.")

    genesis = load_json(homes[0] / "config" / "genesis.json")
    validators = genesis["validators"]
    public_keys = [base64.b64decode(item["pub_key"]["value"], validate=True) for item in validators]
    if (
        len(validators) != 4 or len(set(public_keys)) != 4
        or any(len(key) != 32 for key in public_keys)
        or any(item["pub_key"]["type"] != "tendermint/PubKeyEd25519" for item in validators)
        or len({int(item["power"]) for item in validators}) != 1
        or int(validators[0]["power"]) <= 0
    ):
        raise ValueError("El génesis requiere cuatro validadores Ed25519 distintos con igual poder.")

    chain_id = "azt-linux-prueba-" + secrets.token_hex(5)
    app_state = {
        "chain_id": chain_id,
        "allow_legacy_transactions": False,
        "validators": sorted(key.hex() for key in public_keys),
        "max_supply": None,
        "initial_allocations": {},
        "genesis_timestamp": 1,
    }
    genesis.update(chain_id=chain_id, app_state=app_state)
    encoded = (json.dumps(genesis, indent=2) + "\n").encode("utf-8")
    genesis_hash = sha256(encoded).hexdigest()
    nodes = []
    p2p = [port + (3 * index if separate_ports else 0) for index in range(4)]

    for index, home in enumerate(homes):
        peers = ",".join(
            f"{node_ids[other]}@{addresses[other]}:{p2p[other]}"
            for other in range(4) if other != index
        )
        endpoint = f"{addresses[index]}:{p2p[index]}"
        rpc_port = p2p[index] + 1
        abci_port = p2p[index] + 2
        configure_toml(home / "config" / "config.toml", {
            ("", "moniker"): f"azteca-{index}",
            ("", "proxy_app"): f"tcp://127.0.0.1:{abci_port}",
            ("rpc", "laddr"): f"tcp://127.0.0.1:{rpc_port}",
            ("rpc", "unsafe"): False,
            ("p2p", "laddr"): "tcp://" + endpoint,
            ("p2p", "external_address"): endpoint,
            ("p2p", "persistent_peers"): peers,
            ("p2p", "addr_book_strict"): False,
            ("p2p", "allow_duplicate_ip"): separate_ports,
            ("p2p", "pex"): False,
        })
        (home / "config" / "genesis.json").write_bytes(encoded)
        save_json(home / "config" / "azteca-chain.json", app_state)
        node = {
            "home": home.name, "id": node_ids[index], "p2p": endpoint,
            "rpc_port": rpc_port, "abci_port": abci_port,
            "chain_id": chain_id, "genesis_sha256": genesis_hash,
        }
        save_json(home / "azteca-node.json", node)
        nodes.append(node)

    manifest = {
        "chain_id": chain_id, "comet_version": version,
        "genesis_sha256": genesis_hash, "local": local,
        "validators": [item["address"].upper() for item in validators], "nodes": nodes,
    }
    save_json(output / "red.json", manifest)
    print(f"Configuración generada en {output}. Génesis SHA-256 {genesis_hash}.")
    return manifest


@contextmanager
def run_node(home, binary, adapter):
    home = home.resolve()
    node = load_json(home / "azteca-node.json")
    genesis_bytes = (home / "config" / "genesis.json").read_bytes()
    if sha256(genesis_bytes).hexdigest() != node["genesis_sha256"]:
        raise ValueError("La huella del génesis cambió.")
    if load_json(home / "config" / "azteca-chain.json") != json.loads(genesis_bytes)["app_state"]:
        raise ValueError("La configuración del adaptador difiere del génesis.")

    executable = Path(adapter).expanduser().resolve(strict=True)
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("AZT_ABCI_")}
    env.update(
        AZT_ABCI_BIND=f"127.0.0.1:{node['abci_port']}",
        AZT_ABCI_CONFIG=str(home / "config" / "azteca-chain.json"),
        AZT_ABCI_DATA_DIR=str(home / "azteca-state"),
    )
    children = []
    with (home / "adaptador.log").open("ab") as app_log, (home / "comet.log").open("ab") as comet_log:
        try:
            app = subprocess.Popen([str(executable)], cwd=home, env=env, stdout=app_log, stderr=subprocess.STDOUT)
            children.append(app)
            deadline = time.monotonic() + 15
            while True:
                if app.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"El adaptador de {home.name} no inició. Consulta adaptador.log.")
                try:
                    with socket.create_connection(("127.0.0.1", node["abci_port"]), timeout=0.5):
                        break
                except OSError:
                    time.sleep(0.2)
            comet = subprocess.Popen([binary, "--home", str(home), "start"], cwd=home, stdout=comet_log, stderr=subprocess.STDOUT)
            children.append(comet)
            print(f"{home.name} iniciado. RPC local 127.0.0.1:{node['rpc_port']}.", flush=True)
            yield comet
        finally:
            for process in reversed(children):
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=8)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()


def verify(manifest, endpoints, seconds):
    if endpoints is None:
        if not manifest["local"]:
            raise ValueError("Indica las cuatro direcciones RPC locales reenviadas con --rpc.")
        endpoints = [f"http://127.0.0.1:{node['rpc_port']}" for node in manifest["nodes"]]
    for endpoint in endpoints:
        url = urlsplit(endpoint)
        if (
            url.scheme != "http" or url.hostname not in ("127.0.0.1", "localhost", "::1")
            or url.username or url.password or not url.port or url.path not in ("", "/")
            or url.query or url.fragment
        ):
            raise ValueError("Usa cuatro URL RPC en loopback, directas o por túnel.")
    client = build_opener(ProxyHandler({}))

    def read(endpoint, path):
        with client.open(endpoint.rstrip("/") + path, timeout=2) as response:
            return json.load(response)["result"]

    deadline = time.monotonic() + seconds
    expected_ids = {node["id"] for node in manifest["nodes"]}
    while True:
        try:
            statuses = [read(endpoint, "/status") for endpoint in endpoints]
            if {row["node_info"]["id"] for row in statuses} != expected_ids:
                raise ValueError("Los RPC no corresponden a las cuatro identidades esperadas.")
            if any(
                row["node_info"]["network"] != manifest["chain_id"] or row["sync_info"]["catching_up"]
                for row in statuses
            ):
                raise ValueError("La red o el estado de sincronización todavía difiere.")
            height = min(int(row["sync_info"]["latest_block_height"]) for row in statuses)
            if height < 3 or any(int(read(endpoint, "/net_info")["n_peers"]) < 3 for endpoint in endpoints):
                raise ValueError("Aún no avanzan los cuatro validadores con todos sus pares.")
            blocks = [read(endpoint, f"/block?height={height}") for endpoint in endpoints]
            hashes = {(row["block_id"]["hash"], row["block"]["header"]["app_hash"]) for row in blocks}
            if len(hashes) != 1 or not all(next(iter(hashes))):
                raise ValueError("El hash de bloque o de aplicación difiere en la altura común.")
            commit = read(endpoints[0], f"/commit?height={height}")["signed_header"]["commit"]
            voters = {
                row["validator_address"].upper() for row in commit["signatures"]
                if int(row["block_id_flag"]) == 2 and row["signature"]
            }
            if len(voters) < 3 or not voters.issubset(set(manifest["validators"])):
                raise ValueError("El bloque común requiere firmas de al menos tres validadores de la red.")
            print(f"PASS. Cuatro nodos, altura común {height}, {len(voters)} votos y hash de aplicación {next(iter(hashes))[1]}.")
            return
        except (OSError, KeyError, TypeError, ValueError) as error:
            if time.monotonic() >= deadline:
                raise RuntimeError(f"La prueba de consenso no pasó: {error}") from error
            time.sleep(1)


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("preparar")
    build.add_argument("--salida", required=True, type=Path)
    build.add_argument("--cometbft", default="cometbft")
    build.add_argument("--puerto-base", type=int)
    mode = build.add_mutually_exclusive_group(required=True)
    mode.add_argument("--local", action="store_true")
    mode.add_argument("--ips", nargs=4, metavar="IP")
    mode.add_argument("--dos-equipos", nargs=2, metavar="IP")

    start = commands.add_parser("iniciar")
    start.add_argument("--nodo", type=Path, required=True)
    start.add_argument("--adaptador", required=True)
    start.add_argument("--cometbft", default="cometbft")

    check = commands.add_parser("verificar")
    check.add_argument("--red", type=Path, required=True)
    check.add_argument("--rpc", nargs=4, metavar="URL")
    check.add_argument("--segundos", type=int, default=90)
    args = parser.parse_args()

    try:
        if args.command == "preparar":
            prepare(args.salida, args.cometbft, args.ips, args.puerto_base, args.dos_equipos)
        elif args.command == "iniciar":
            comet_version(args.cometbft)

            def stop_on_term(_signal, _frame):
                raise KeyboardInterrupt

            signal.signal(signal.SIGTERM, stop_on_term)
            with run_node(args.nodo, args.cometbft, args.adaptador) as comet:
                if comet.wait():
                    raise RuntimeError("CometBFT terminó con error. Consulta comet.log.")
        else:
            verify(load_json(args.red), args.rpc, args.segundos)
    except KeyboardInterrupt:
        return
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()