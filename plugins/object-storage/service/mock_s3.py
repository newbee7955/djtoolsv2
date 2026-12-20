"""Loopback-only S3 fixture. Synthetic credentials, no disk or external service."""
import hashlib
import hmac
import time
import datetime
import urllib.parse as url
import xml.etree.ElementTree as ET
from http.server import BaseHTTPRequestHandler, HTTPServer
from xml.sax.saxutils import escape

objects = {"hello.txt": b"hello\nworld\r\n", "folder/inner.txt": b"test"}
parts = {}
secret = b"AWS4fixture-secret"


def sha(b):
    return hashlib.sha256(b).hexdigest()


def signature(key, data):
    return hmac.new(key, data.encode(), "sha256").digest()


class S3(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send(self, code=200, data=b"", tag=None):
        if isinstance(data, str):
            data = data.encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(data)))
        if tag:
            self.send_header("ETag", tag)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    def verify(self, path, blob):
        pairs = url.parse_qsl(path.query, keep_blank_values=True)
        args = dict(pairs)
        auth = self.headers.get("Authorization")
        if auth:
            assert auth.startswith("AWS4-HMAC-SHA256 ")
            keys = dict(s.split("=", 1) for s in auth.split(" ", 1)[1].split(", "))
            cred, headers, expected = (keys[k] for k in ("Credential", "SignedHeaders", "Signature"))
            date = self.headers["x-amz-date"]
            content = sha(blob)
            assert self.headers["x-amz-content-sha256"] == content
        else:
            cred, headers, expected, date = (args["X-Amz-" + k] for k in ("Credential", "SignedHeaders", "Signature", "Date"))
            when = datetime.datetime.strptime(date, "%Y%m%dT%H%M%SZ").replace(tzinfo=datetime.timezone.utc)
            assert time.time() < when.timestamp() + int(args["X-Amz-Expires"])
            content = "UNSIGNED-PAYLOAD"
        access, scope = cred.split("/", 1)
        assert access == "fixture-access" and scope == date[:8] + "/us-east-1/s3/aws4_request"
        query = url.urlencode(sorted((k, v) for k, v in pairs if k != "X-Amz-Signature"), quote_via=url.quote)
        signed = "".join(k + ":" + self.headers[k] + "\n" for k in headers.split(";"))
        req = "\n".join((self.command, path.path, query, signed, headers, content))
        key = secret
        for part in scope.split("/"):
            key = signature(key, part)
        payload = "AWS4-HMAC-SHA256\n" + date + "\n" + scope + "\n" + sha(req.encode())
        assert hmac.compare_digest(signature(key, payload).hex(), expected)
        return args

    def handle_request(self):
        path = url.urlsplit(self.path)
        data = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        try:
            q = self.verify(path, data)
        except (KeyError, TypeError, AssertionError, ValueError):
            return self.send(403)
        if path.path == "/":
            return self.send(200, "<ListAllMyBucketsResult><Buckets><Bucket><Name>sample</Name></Bucket></Buckets></ListAllMyBucketsResult>")
        if not path.path.startswith("/sample/"):
            return self.send(403)
        key = url.unquote(path.path.removeprefix("/sample/"))
        if "list-type" in q:
            prefix = q["prefix"]
            groups = set()
            rows = []
            for name, value in sorted(objects.items()):
                if name.startswith(prefix):
                    relative = name[len(prefix):]
                    if "/" in relative:
                        groups.add(prefix + relative.split("/")[0] + "/")
                    else:
                        rows.append(f"<Contents><Key>{escape(name)}</Key><Size>{len(value)}</Size><ETag>&quot;{sha(value)}&quot;</ETag><LastModified>2026-12-10T09:01:32Z</LastModified></Contents>")
            rows.extend(f"<CommonPrefixes><Prefix>{escape(g)}</Prefix></CommonPrefixes>" for g in sorted(groups))
            return self.send(200, "<ListBucketResult>" + "".join(rows) + "</ListBucketResult>")
        if self.command in ("GET", "HEAD"):
            if key not in objects:
                return self.send(404)
            return self.send(data=objects[key])
        if self.command == "DELETE":
            if "uploadId" in q:
                parts.clear()
            else:
                objects.pop(key, None)
            return self.send(204)
        if self.headers.get("If-None-Match") == "*" and key in objects:
            return self.send(412)
        if "uploads" in q:
            parts.clear()
            return self.send(200, "<InitiateMultipartUploadResult><UploadId>sample+/=</UploadId></InitiateMultipartUploadResult>")
        if "partNumber" in q:
            assert q["uploadId"] == "sample+/="
            parts[int(q["partNumber"])] = data
            if key == "cancel.bin":
                time.sleep(0.3)
            return self.send(tag='"' + sha(data) + '"')
        if "uploadId" in q:
            tree = ET.fromstring(data)
            for i, part in enumerate(tree, 1):
                assert part.findtext("ETag").strip('"') == sha(parts[i])
            objects[key] = b"".join(parts[i] for i in sorted(parts))
            parts.clear()
            return self.send(200, "<CompleteMultipartUploadResult/>")
        if "x-amz-copy-source" in self.headers:
            if key == "failure.txt":
                return self.send(200, "<Error><Code>InternalError</Code></Error>")
            original = url.unquote(self.headers["x-amz-copy-source"]).removeprefix("/sample/")
            objects[key] = objects[original]
            return self.send(200, "<CopyObjectResult/>")
        objects[key] = data
        self.send()


S3.do_GET = S3.do_HEAD = S3.do_PUT = S3.do_DELETE = S3.do_POST = S3.handle_request
if __name__ == "__main__":
    server = HTTPServer(("127.0.0.1", 0), S3)
    print(server.server_port, flush=True)
    server.serve_forever()