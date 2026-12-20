'use strict';
const $ = s => document.querySelector(s);
const notice = message => $('#notice').textContent = message;
let previous = '', busy = false;
function connected(ok) {
  $('main').hidden = !ok;
  $('#pair').hidden = ok;
  if (!ok) {
    previous = '';
    $('#files').replaceChildren();
    $('#messages').replaceChildren();
  }
}
async function api(path, body) {
  const res = await fetch(path, body === undefined ? {} : {method:'POST', headers:{'X-DJ':'1'}, body});
  if (res.status === 401) connected(false);
  if (!res.ok) throw Error(await res.text());
  return res;
}
function show(data) {
  const files = $('#files'), messages = $('#messages');
  files.textContent = data.files.length ? '' : '暂无共享文件';
  for (const f of data.files) {
    const a = document.createElement('a');
    a.href = '/file/' + f.id;
    a.download = f.name;
    a.textContent = f.name + ' · ' + f.size + ' 字节 ↓';
    files.append(a);
  }
  messages.replaceChildren();
  for (const m of data.messages.reverse()) {
    const line = document.createElement('article'), meta = document.createElement('small'), copy = document.createElement('button');
    meta.textContent = m.sender + ' · ' + m.time;
    copy.textContent = '复制';
    copy.onclick = () => {
      const tmp = document.createElement('textarea');
      tmp.value = m.text;
      document.body.append(tmp);
      tmp.select();
      copy.textContent = document.execCommand('copy') ? '已复制' : '请长按复制';
      tmp.remove();
    };
    line.append(meta,copy,'\n',m.text);
    messages.append(line);
  }
}
async function refresh() {
  try {
    const raw = await (await api('/state')).text();
    if (raw !== previous) { show(JSON.parse(raw)); previous = raw; }
    connected(true);
    notice('');
  } catch (e) { notice(e.message); }
}
async function pair(code) {
  try { await api('/pair', code); $('#pin').value = ''; await refresh(); }
  catch (e) { notice(e.message); }
}
$('form').onsubmit = event => { event.preventDefault(); pair($('#pin').value); };
$('#leave').onclick = async () => {
  try { await api('/leave',''); connected(false); }
  catch(e) { notice(e.message); }
};
$('#send').onclick = async () => {
  const input = $('textarea');
  if (!input.value.trim()) return;
  try { await api('/message',input.value); input.value = ''; await refresh(); }
  catch(e) { notice(e.message); }
};
function upload(file) {
  return new Promise((resolve,reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open('POST','/upload/' + encodeURIComponent(file.name));
    xhr.setRequestHeader('X-DJ','1');
    xhr.upload.onprogress = e => { if(e.lengthComputable) $('progress').value = e.loaded / e.total; };
    xhr.onerror = xhr.onabort = () => reject(Error('传输中断，请检查网络及配对状态'));
    xhr.onload = () => xhr.status === 200 ? resolve() : reject(Error(xhr.responseText));
    xhr.send(file);
  });
}
for (const input of document.querySelectorAll('input[type=file]')) input.onchange = async () => {
  const files = Array.from(input.files), status = $('#progress');
  input.value = '';
  if (busy || !files.length) return;
  if (files.length > 16 || files.some(f => f.size > 256*1024*1024) || files.reduce((n,f)=>n+f.size,0)>512*1024*1024) {
    status.textContent = '超过文件数量或大小限制'; return;
  }
  busy = true;
  let sent = 0;
  try {
    for(const f of files) {
      $('progress').value = 0;
      status.textContent = (sent+1) + '/' + files.length + ' · ' + f.name;
      await upload(f); sent++; $('progress').value = 1;
    }
    status.textContent = '已发送 ' + sent + ' 个文件';
  } catch(e) { status.textContent += ' · ' + e.message + '，已完成 ' + sent + ' 项'; }
  finally { busy = false; }
};
const ticket = new URLSearchParams(location.hash.slice(1)).get('pair');
history.replaceState(null,'','/');
if(ticket) pair(ticket); else refresh();
setInterval(() => { if (!$('main').hidden && !document.hidden) refresh(); },3000);
document.addEventListener('visibilitychange',()=>{ if(!document.hidden) refresh(); });
