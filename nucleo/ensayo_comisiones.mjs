// Modelo contable aislado con identidades y cantidades exclusivas de este ensayo.
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign, verify } from 'node:crypto';

const keys = Object.fromEntries(['titular', 'comercio', 'veto'].map(name =>
  [name, generateKeyPairSync('ed25519')]));

// Cotización en centavos MXN para una orden de un único remitente.
function cotizarOrden(remitente, pagos) {
  assert.ok(pagos.length > 0);
  const porDestino = new Map();
  for (const [destino, centavos] of pagos) {
    assert.ok(destino && destino !== remitente && typeof centavos === 'bigint' && centavos > 0n);
    porDestino.set(destino, (porDestino.get(destino) ?? 0n) + centavos);
  }
  let total = 0n;
  for (const monto of porDestino.values()) {
    const porcentaje = (monto + 5000n) / 10000n;
    total += porcentaje < 10n ? 10n : porcentaje > 500n ? 500n : porcentaje;
  }
  return porDestino.size >= 5 ? (total * 7n + 5n) / 10n : total;
}

const cinco = ['a', 'b', 'c', 'd', 'e'].map(destino => [destino, 100000n]);
assert.equal(cotizarOrden('origen', cinco), 35n);
assert.equal(cotizarOrden('origen', cinco.slice(1)), 40n);
assert.equal(cotizarOrden('origen', [...cinco.slice(1), cinco[1]]), 50n);
assert.equal(cotizarOrden('origen', cinco.map(([d]) => [d, 1n])), 35n);
assert.equal(cotizarOrden('origen', cinco.map(([d]) => [d, 20000000n])), 1750n);
assert.equal(cotizarOrden('origen', [...cinco.slice(1), ['a', 145000n]]), 39n);
for (const [amount, fee] of [[1n,10n], [104999n,10n], [105000n,11n], [1000000n,100n], [5000000n,500n], [9000000n,500n]]) {
  assert.equal(cotizarOrden('origen', [['a', amount]]), fee);
}
assert.throws(() => cotizarOrden('a', cinco));
assert.throws(() => cotizarOrden('origen', [['a', 0n]]));
console.log('PASS: tarifas individuales y por lote en centavos MXN.');
const initial = {
  azt: { titular: 1000n, destino: 0n },
  gas: { titular: 0n, comercio: 7n },
  collected: 0n, pending: null, frozen: false, nonce: 0,
};

function payload(role, tx) {
  return Buffer.from(JSON.stringify(['azteca-ensayo-gas-1', role, tx.action,
    tx.nonce, tx.owner, tx.recipient, tx.amount, tx.payer, tx.fee, tx.reserve]));
}

function authorize(role, signer, tx) {
  return sign(null, payload(role, tx), keys[signer].privateKey);
}

function check(role, signer, tx, signature) {
  assert.ok(signature && verify(null, payload(role, tx), keys[signer].publicKey, signature),
    'Falta autorización válida de ' + role);
}

function submit(previous, tx, signatures) {
  const s = structuredClone(previous);
  const amount = BigInt(tx.amount), fee = BigInt(tx.fee), reserve = BigInt(tx.reserve);
  assert.equal(tx.owner, 'titular');
  assert.equal(tx.recipient, 'destino');
  assert.equal(tx.nonce, s.nonce + 1, 'Nonce incorrecto');
  assert.ok(!s.frozen && amount > 0n);
  if (tx.action === 'veto') {
    check('veto', 'veto', tx, signatures.veto);
    assert.ok(s.pending && s.pending.amount === amount && s.pending.reserve === fee);
    assert.ok(tx.payer === 'reserva' && reserve === 0n);
    s.collected += s.pending.reserve;
    s.pending = null;
    s.frozen = true;
  } else {
    assert.ok(tx.action === 'pago' || tx.action === 'solicitud');
    check('titular', tx.owner, tx, signatures.owner);
    check('comisión', tx.payer, tx, signatures.sponsor);
    assert.equal(fee, 2n);
    assert.equal(reserve, tx.action === 'solicitud' ? 3n : 0n);
    assert.ok(s.gas[tx.payer] >= fee + reserve, 'Gas insuficiente');
    s.gas[tx.payer] -= fee + reserve;
    s.collected += fee;
    if (tx.action === 'pago') {
      assert.ok(s.azt[tx.owner] >= amount, 'AZT insuficiente');
      s.azt[tx.owner] -= amount;
      s.azt[tx.recipient] += amount;
    } else {
      assert.equal(s.pending, null);
      s.pending = { amount, reserve };
    }
  }
  s.nonce = tx.nonce;
  assert.equal(s.azt.titular + s.azt.destino, 1000n);
  assert.equal(s.gas.titular + s.gas.comercio + s.collected + (s.pending?.reserve ?? 0n), 7n);
  return s;
}

const payment = { action: 'pago', nonce: 1, owner: 'titular', recipient: 'destino',
  amount: '100', payer: 'comercio', fee: '2', reserve: '0' };
function approvals(tx) {
  return { owner: authorize('titular', 'titular', tx), sponsor: authorize('comisión', 'comercio', tx) };
}
const signed = approvals(payment);
assert.throws(() => submit(initial, payment, { owner: signed.owner }), /comisión/);
assert.throws(() => submit(initial, payment, { sponsor: signed.sponsor }), /titular/);
const modified = { ...payment, amount: '101' };
assert.throws(() => submit(initial, modified, { ...approvals(modified), sponsor: signed.sponsor }), /comisión/);
const paid = submit(initial, payment, signed);
assert.equal(paid.azt.destino, 100n);
assert.equal(paid.gas.titular, 0n);
assert.equal(paid.gas.comercio, 5n);
assert.throws(() => submit(paid, payment, signed), /Nonce/);
const request = { ...payment, action: 'solicitud', nonce: 2, reserve: '3' };
const requested = submit(paid, request, approvals(request));
assert.equal(requested.gas.comercio, 0n);
const veto = { ...request, action: 'veto', nonce: 3, payer: 'reserva', fee: '3', reserve: '0' };
assert.throws(() => submit(requested, veto, {}), /veto/);
const vetoSignature = { veto: authorize('veto', 'veto', veto) };
const frozen = submit(requested, veto, vetoSignature);
assert.ok(frozen.frozen && frozen.pending === null);
assert.deepEqual(frozen.azt, paid.azt);
assert.equal(frozen.collected, 7n);
assert.throws(() => submit(frozen, veto, vetoSignature), /Nonce/);
console.log('PASS: pago patrocinado, veto con saldo de gas cero, conservación de saldos y rechazo de firmas inválidas o repetidas.');
