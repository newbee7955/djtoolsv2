// Stateless fixture. Only signs session requests from a new throwaway Android peer.
const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const {readFileSync} = require("node:fs");
const input = JSON.parse(readFileSync(0, "utf8"));

function device(der) {
    const n = crypto.createHash("sha256").update(der).digest().readUIntBE(0, 6);
    return String((n % 900000000) + 100000000).match(/.../g).join(" ");
}
function signed(msg) {
    return Buffer.from(JSON.stringify(["doujiao-peer-v2", 1, msg.type, msg.from,
        msg.to, msg.timestamp, msg.payload]));
}
function verify(msg, der) {
    assert.equal(device(der), msg.from);
    const key = crypto.createPublicKey({key:der, type:"spki", format:"der"});
    const data = msg.type === "register"
        ? Buffer.from(JSON.stringify(["doujiao-register-v2", msg.from,
            msg.timestamp, msg.payload.challenge]))
        : signed(msg);
    assert(crypto.verify(null, data, key, Buffer.from(msg.sig, "base64")));
}
if (input.verify) {
    verify(input.verify, Buffer.from(input.publicKey, "base64"));
} else {
    const {to, code} = input;
    assert.match(to, /^\d{3} \d{3} \d{3}$/);
    const {privateKey, publicKey} = crypto.generateKeyPairSync("ed25519");
    const der = publicKey.export({format:"der",type:"spki"});
    const from = device(der);
    const sessionId = "s_" + crypto.randomUUID();
    const nonce = crypto.randomBytes(16).toString("hex");
    const timestamp = Date.now();
    const payload = {sessionId, fromDisplayName:"豆角 Android", permission:"control"};
    if (code) {
        assert.match(code, /^\d{6}$/);
        const proof = ["pair-v2", from.replaceAll(" ", ""), to.replaceAll(" ", ""), sessionId, nonce];
        payload.pairingProof = crypto.createHmac("sha256",code).update(JSON.stringify(proof)).digest("hex");
    }
    Object.assign(payload,{nonce,timestamp});
    const msg = {v:1, type:"session-request", from, to, timestamp, publicKey:der.toString("base64"), payload};
    msg.sig = crypto.sign(null, signed(msg), privateKey).toString("base64");
    verify(msg, der);
    process.stdout.write(JSON.stringify(msg));
}
