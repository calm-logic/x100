import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const sources = join(
  root,
  "node_modules/react-native-tcp-socket/android/src/main/java/com/asterinet/react/tcpsocket",
);

const lines = (...parts) => parts.join("\n");

const patches = {
  "SSLCertificateHelper.java": [
    [
      lines(
        '                    certDetails.putString("modulus", getModulus(cert));',
        '                    certDetails.putInt("bits", getModulusBitLength(cert));',
        '                    certDetails.putString("exponent", "0x" + getExponent(cert));',
      ),
      lines(
        "                    if (cert.getPublicKey() instanceof RSAPublicKey) {",
        '                        certDetails.putString("modulus", getModulus(cert));',
        '                        certDetails.putInt("bits", getModulusBitLength(cert));',
        '                        certDetails.putString("exponent", "0x" + getExponent(cert));',
        "                    }",
      ),
    ],
  ],
  "TcpSocketClient.java": [
    [
      lines("import java.util.Arrays;", ""),
      lines("import java.util.Arrays;", "import java.util.Collections;", ""),
    ],
    [
      lines("import javax.net.ssl.SSLSocket;", ""),
      lines(
        "import javax.net.ssl.SNIHostName;",
        "import javax.net.ssl.SSLParameters;",
        "import javax.net.ssl.SSLSocket;",
        "",
      ),
    ],
    [
      lines("    private Socket socket;", ""),
      lines("    private Socket socket;", "    private String remoteHost;", ""),
    ],
    [
      "        if (socket instanceof SSLSocket) ((SSLSocket) socket).startHandshake();",
      lines(
        "        remoteHost = address;",
        "        if (socket instanceof SSLSocket) {",
        "            setServerName((SSLSocket) socket, remoteHost);",
        "            ((SSLSocket) socket).startHandshake();",
        "        }",
      ),
    ],
    [
      lines(
        "        sslSocket.setUseClientMode(true);",
        "        sslSocket.startHandshake();",
      ),
      lines(
        "        sslSocket.setUseClientMode(true);",
        "        setServerName(sslSocket, remoteHost);",
        "        sslSocket.startHandshake();",
      ),
    ],
    [
      lines("    private boolean containsKey(ReadableArray array, String key) {", ""),
      lines(
        "    private static void setServerName(SSLSocket sslSocket, String host) {",
        '        if (host == null || host.isEmpty() || host.contains(":") || host.matches("[0-9.]+")) return;',
        "        SSLParameters params = sslSocket.getSSLParameters();",
        "        params.setServerNames(Collections.singletonList(new SNIHostName(host)));",
        "        sslSocket.setSSLParameters(params);",
        "    }",
        "",
        "    private boolean containsKey(ReadableArray array, String key) {",
        "",
      ),
    ],
  ],
};

const occurrences = (text, part) => text.split(part).length - 1;

for (const [name, replacements] of Object.entries(patches)) {
  const file = join(sources, name);
  const original = readFileSync(file, "utf8");
  let text = original;
  for (const [before, after] of replacements) {
    if (occurrences(text, after) === 1) continue;
    if (occurrences(text, before) !== 1) {
      throw new Error(
        `patch-tcp-socket: ${name} is not what the patch expects near:\n${before}\nCheck the installed react-native-tcp-socket version.`,
      );
    }
    text = text.replace(before, () => after);
  }
  if (text !== original) writeFileSync(file, text);
  console.log(`patch-tcp-socket: ${name} ${text === original ? "already patched" : "patched"}`);
}
