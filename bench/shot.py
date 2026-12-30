#!/usr/bin/env python3
"""A screenshot of the GUI's page, with made-up chats and no window.

The page (crates/ttuyrmsh-gui/ui) is served on 127.0.0.1 and opened in a
headless Chrome with a stand-in for Tauri's bridge: the chats and messages
are fixtures (Ana, Bia, Caio), nothing reads the cache or the network. For
checking how the page looks while someone works on the machine. Chrome
lays it out, not WebKit: close, not identical.

    python3 -I bench/shot.py --out /tmp/gui.png [--width 1300 --height 860]
"""
import argparse, base64, functools, http.server, json, os, subprocess, sys, tempfile, threading, time, urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench import WS  # noqa: E402

UI = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "ttuyrmsh-gui", "ui")
DAY = 24 * 3600 * 1000


EMOJI_AT = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/ID/default/50_f.png"


def fixtures(now):
    chats = [
        dict(id="19:design@thread.v2", title="Design review", preview="Bia: Ficou ótimo, só ajustaria o espaçamento", ms=now - 60_000, unread=True, muted=False, kind="group"),
        dict(id="19:ana_me@unq.gbl.spaces", title="Ana Souza", preview="You: Combinado, te mando até amanhã", ms=now - 3_600_000, unread=False, muted=False, kind="one"),
        dict(id="48:notes", title="Mia Prado (You)", preview="You: lista de compras", ms=now - 2 * 3_600_000, unread=False, muted=False, kind="notes"),
        dict(id="19:meeting_x@thread.v2", title="Weekly sync", preview="Caio: Até semana que vem!", ms=now - DAY, unread=False, muted=False, kind="meeting"),
        dict(id="19:caio_me@unq.gbl.spaces", title="Caio Lima", preview="Valeu!", ms=now - 3 * DAY, unread=False, muted=False, kind="one"),
    ]
    for c in chats:
        c.update(key="8:orgid:" + c["title"].split()[0].lower() if c["kind"] == "one" else c["id"], tags=[], real=c["title"], hidden=False, read_ms=0, claude=0, link="https://teams.microsoft.com/l/chat/" + c["id"])
    chats[0]["picture"] = "/photo/group"
    chats[1]["tags"] = ["design"]
    chats[0]["read_ms"] = now - 2_000_000
    chats[4]["muted"] = True
    chats[1]["claude"] = 2
    chats[3]["claude"] = 1
    def msg(i, ms, sender, html, mine=False, **kw):
        return dict(dict(id=ms, cmid=f"c{i}", sender=sender, sender_mri=f"8:orgid:{i}", mine=mine, ms=ms, html=html, edited=False,
                         deleted=False, reactions=[], files=[], event=None, event_url=None, event_icon=None, forwards=[], mentions=[]), **kw)
    def emoji(key, glyph):
        return f'<img class="emoji" data-id="{key}" alt="{glyph}" src="{EMOJI_AT.replace("ID", key)}">'

    def react(key, emoji, n, mine=False):
        return dict(key=key, emoji=emoji, picture=EMOJI_AT.replace("ID", "yes" if key == "like" else key), n=n, mine=mine, who=(["You"] if mine else []) + ["Ana Souza", "Caio Lima"][:n - mine], mris=(["8:me"] if mine else []) + ["8:ana", "8:caio"][:n - mine])
    pic = ('<img class="pic" src="data:image/svg+xml;base64,' + base64.b64encode(
        b'<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="320" height="180" fill="#c7d0f0"/>'
        b'<circle cx="250" cy="50" r="22" fill="#fff4ce"/><path d="M0 180 L90 90 L160 150 L220 110 L320 180Z" fill="#5b5fc7"/></svg>').decode()
        + '" width="320" height="180" alt="image">')
    t = now - DAY - 3_600_000
    design = [
        msg(1, t, "Ana Souza", "<p>Pessoal, subi a nova versão da tela de chats.</p>"),
        msg(2, t + 60_000, "Ana Souza", '<p>O link está no <a href="https://example.com">board</a>.</p>'),
        msg(3, t + 600_000, "Caio Lima", "<p>Olhei agora: a lista ficou bem mais leve " + emoji("clap", "👏") + "</p>" + pic, reactions=[react("like", "👍", 2, True), react("heart", "❤️", 1)]),
        msg(31, t + 660_000, "Caio Lima", "", files=[dict(name="layout-v2.fig", kind="fig", url="https://example.com/f")]),
        msg(33, t + 670_000, "Caio Lima", "", files=[dict(name="cartaz.jpeg", kind="jpeg", url="https://example.com/c", preview=["/photo/group", [387, 516]])]),
        msg(32, t + 680_000, "Caio Lima", '<p>Referência: <a href="https://example.com/guia">https://example.com/guia</a></p>',
            links=[dict(url="https://example.com/guia", title="Guia de espaçamento", site="example.com",
                        description="Como alinhar listas e cartões numa grade de 4 px, com exemplos.", image=None)]),
        msg(32, t + 700_000, "", "", event="Caio Lima added Bia Rocha", event_icon="user-plus"),
        msg(35, t + 720_000, "Bia Rocha", '<p>de outro chat, pra referência:</p><blockquote class="fwd"><p>O limite de memória fica em 250 MB com tudo ligado.</p></blockquote>',
            forwards=[dict(name="Caio Lima", mri="8:orgid:3", ms=t - 3 * DAY)]),
        msg(33, t + 760_000, "Caio Lima", "", deleted=True),
        msg(34, t + 820_000, "", "", event="Call ended 12m 5s", event_icon="video-camera"),
        msg(4, now - 3_000_000, "", "<p>Vou testar no meu notebook à tarde.</p>", mine=True),
        msg(5, now - 2_900_000, "", "<p>Alguém lembra qual era o <b>limite de memória</b> que combinamos?</p>", mine=True, edited=True),
        msg(6, now - 120_000, "Bia Rocha", '<blockquote class="quote" data-mid="' + str(now - 2_900_000) + '"><strong>Ana Souza</strong><p>Alguém lembra qual era o limite de memória que combinamos?</p></blockquote><p><span class="mention" data-item="0">Ana Souza</span>, 250 MB com tudo ligado.</p>', mentions=[["0", "8:orgid:1"]]),
        msg(8, now - 90_000, "Bia Rocha", '<p>troca o <code>limite</code> aqui:</p><pre class="language-ruby"><code><span class="hljs-keyword">def</span> <span class="hljs-function">limite</span>(tudo)  <span class="hljs-comment"># em MB</span><br>  tudo ? 250 : <span class="hljs-function">Config</span>.fetch(<span class="hljs-string">"limite"</span>)<br><span class="hljs-keyword">end</span></code></pre>'),
        msg(7, now - 60_000, "Bia Rocha", "<p>Ficou ótimo, só ajustaria o espaçamento entre as bolhas.</p>"),
    ]
    # a poll from a bot (Easy Poll's shape): the page asks for its view
    # (card_view) and votes (card_action), answered by the stand-in below
    weekly = [
        msg(40, now - DAY - 600_000, "Caio Lima", "<p>Votem aí pra gente fechar a data 👇</p>"),
        msg(42, now - DAY - 570_000, "Easy Poll", "<p><b>Poll</b></p><p>Qual dia fica melhor?</p><p>○ Terça</p><p>○ Quinta</p><p><i>[Submit] in Teams</i></p>", card_ask="r0"),
        # an image sent as a file whose size Teams doesn't give (a .jfif)
        msg(43, now - DAY - 560_000, "Caio Lima", "", files=[dict(name="foto.jfif", kind="jfif", url="https://example.com/j", preview=[pic.split('"')[3], None])]),
        msg(41, now - DAY - 540_000, "Easy Poll", "<p><b>Poll</b></p><p>Qual dia fica melhor?</p><p>○ Terça</p><p>○ Quinta</p><p><i>[Submit] in Teams</i></p>", card_ask="r1"),
    ]
    return chats, {"19:design@thread.v2": design, "19:meeting_x@thread.v2": weekly}


MOCK = """
(() => {
  const data = __DATA__;
  // the app serves these from its own folder; without a network, glyphs
  window.__TTUYRMSH_EMOJI__ = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/ID/default/50_f.png";
  const EMOJI = [["smile", "🙂", "Smile"], ["smileeyes", "😊", "Smiling eyes"], ["laugh", "😆", "Laugh"], ["rofl", "🤣", "Rolling on the floor"], ["heart", "❤️", "Heart"], ["hearteyes", "😍", "Heart eyes"], ["cool", "😎", "Cool"], ["party", "🥳", "Party"], ["fire", "🔥", "Fire"], ["yes", "👍", "Thumbs up"], ["clap", "👏", "Clapping hands"], ["praying", "🙏", "Praying"], ["launch", "🚀", "Rocket"], ["target", "🎯", "Target"], ["think", "🤔", "Thinking"], ["sad", "😢", "Sad"], ["surprised", "😮", "Surprised"], ["angry", "😠", "Angry"]].map(([id, g, n]) => [id, g, n, id, ["yes", "clap", "praying"].includes(id)]);
  const handlers = {};
  const DAY_MS = 864e5;
  window.__TTUYRMSH_CHATS__ = data.chats;
  window.__TTUYRMSH_LIVE__ = true;
  window.__TTUYRMSH_PERSON__ = "/photo/";
  window.__emit = (name, payload) => (handlers[name] || []).forEach((h) => h({ payload }));
  // the poll as the bot shows it: to vote, then its results with your vote
  const pollCard = (voted) => {
    const head = [{ kind: "html", html: "<p><b>" + (voted == null ? "Poll" : "Result") + "</b></p><p>Open | Non-anonymous</p>" },
      { kind: "buttons", buttons: [{ title: "Refresh", url: null, execute: "/body/0/actions/0", inputs: false, enabled: true, positive: false }, { title: "Edit poll", url: null, execute: null, inputs: true, enabled: true, positive: false }] },
      { kind: "html", html: "<p><b>Qual dia fica melhor?</b></p>" }];
    if (voted == null) return { rev: "vote", refresh: false, parts: head.concat([
      { kind: "input", input: "choice", id: "selectedAnswers", label: "", required: true, error: "", placeholder: "", value: "", multi: false, choices: [{ title: "Terça", value: "t" }, { title: "Quinta", value: "q" }] },
      { kind: "buttons", buttons: [{ title: "Submit", url: null, execute: "/actions/0", inputs: true, enabled: true, positive: true }] }]) };
    const t = voted === "t";
    return { rev: "results", refresh: false, parts: head.concat([{ kind: "html", html: `<p>Terça</p><p>${t ? 67 : 33}% (${t ? 2 : 1})</p><p>${t ? "Ana Souza, You" : "Ana Souza"}</p><p>Quinta</p><p>${t ? 33 : 67}% (${t ? 1 : 2})</p><p>${t ? "Caio Lima" : "Caio Lima, You"}</p><p><b>Total: 100% (3)</b></p>` }]) };
  };
  const invoke = async (cmd, a = {}) => {
    // the login over: Teams and Outlook answer nothing (window.__OUT), and what was asked is counted
    (window.__asked ||= []).push(cmd);
    (window.__calls ||= []).push([cmd, a]); // for a --js check
    if (window.__OUT && ["sections", "saved_ids", "scheduled_list", "me", "presence", "reminders_list", "agenda", "activity_list", "teams_settings", "mail_folders", "chat_info"].includes(cmd)) throw "token endpoint: invalid_grant — AADSTS70043";
    switch (cmd) {
      case "clip_list": return a.kind === "sound" ? ["risada.wav", "tambores.wav"] : ["já volto.png", "dancinha.gif", "abertura com um nome bem comprido mesmo, daqueles.film"];
      case "chats": return data.chats;
      case "sign_in_code": return ["https://login.microsoft.com/device", "K7PQ2XWN9"];
      case "qr_code": return [29, "1111111001011100100100111111110000010110100111111001000001101110100010111010110010111011011101000011111000100101110110111010101100100111001011101100000100010010000111010000011111111010101010101010111111100000000011111101100100000000101010100001001111011000100101101000010100011010011100100110111111111101000110010110111000011000101100111100111100101100101011100000110000100101110101101101001001000111001001100000100010101001000101010110001100000100110011011100101001100111101110101101111001011011001010011101010001110011011001001011110100000011010001101001001011110010110000011010100101100110000111101111100000000000010101100100010001011111111110011110101101101011011100000100010011011101000110111011101011110010010011111000110111010000001101100100110111101110101110101000001001110011000001001110101110111110001011111110100101001101111100011"];
      case "sign_in_code_wait": return new Promise(() => {});
      case "update_status": case "update_check": return { current: "0.1.0", new: window.__NEW ? { version: "0.2.0", page: "https://example.com" } : null, auto: true, checked_ms: Date.now(), installs: true };
      case "update_install": return new Promise((r) => setTimeout(r, 300));
      case "mail_folders": return [
        { id: "F-inbox", name: "Caixa de Entrada", well_known: "inbox", unread: 2, total: 9, depth: 0 },
        { id: "F-follow", name: "⏰ Acompanhar", well_known: null, unread: 0, total: 30, depth: 1 },
        { id: "F-err", name: "🪲 Erros", well_known: null, unread: 15, total: 80, depth: 1 },
        { id: "F-sent", name: "Itens Enviados", well_known: "sentitems", unread: 0, total: 40, depth: 0 },
        { id: "F-arch", name: "Arquivo Morto", well_known: "archive", unread: 0, total: 120, depth: 0 },
        { id: "F-junk", name: "Lixo Eletrônico", well_known: "junkemail", unread: 0, total: 0, depth: 0 },
        { id: "F-del", name: "Itens Excluídos", well_known: "deleteditems", unread: 8, total: 30, depth: 0 },
        { id: "F-proj", name: "Projetos", well_known: null, unread: 0, total: 12, depth: 0 }];
      case "mail_threads": {
        const n = Date.now(), r = (conversation, subject, people, ago, kw = {}) => Object.assign({ conversation, subject, people, emails: people.map((p) => p.split(" ")[0].toLowerCase() + "@example.com"), ms: n - ago, count: 1, unread: 0, notice: false, preview: "", attachments: false, flagged: false, important: false, focused: true, mine: false, categories: [] }, kw);
        if (a.folder !== "F-inbox") return [r("c9", "Cronograma do trimestre", ["Caio Lima"], 9 * DAY_MS, { count: 3, preview: "Segue a versão final." })];
        return [
          r("c1", "Orçamento 2027", ["Bia Rocha", "Ana Souza"], 20 * 60e3, { count: 4, unread: 1, preview: "Fechei os números de março, dá uma olhada na aba nova", attachments: true, categories: ["[e-mails] fit"], important: true }),
          r("c2", "Seu código de verificação", ["Portal de Compras"], 50 * 60e3, { notice: true, unread: 1, preview: "Use 482913 para entrar. O código expira em 10 minutos." }),
          r("c3", "Visita técnica na quinta", ["Caio Lima"], 3 * 3600e3, { count: 2, preview: "Pode ser às 14h?", mine: true, flagged: true, categories: ["[e-mails] fit"] }),
          r("c4", "Novidades de dezembro", ["Boletim Lume"], 26 * 3600e3, { notice: true, preview: "As melhores dicas para fechar o ano" }),
          r("c5", "Acesso ao painel", ["Ana Souza"], 2 * DAY_MS, { preview: "Liberei seu usuário, testa e me avisa" }),
        ];
      }
      case "mail_file": return "/home/mia/Downloads/orcamento-2027.xlsx";
      case "mail_message_act": return null;
      case "mail_ignore": return null;
      case "work_lists": return [{ id: "jira-1", name: "Minhas issues", source: "jira", filter: "assignee = currentUser()" }, { id: "github-1", name: "PRs para revisar", source: "github", filter: "is:pr is:open review-requested:@me" }];
      case "work_items": return a.id === "jira-1"
        ? [[{ key: "LUME-42", title: "Tela de login some no tema escuro", url: "https://example.atlassian.net/browse/LUME-42", status: "Em andamento", state: "doing", who: "Ana Souza", author: "Ana Souza", face: "/photo/ana", ms: Date.now() - 3600e3, kind: "Bug" }, { key: "LUME-40", title: "Exportar orçamento em PDF", url: "https://example.atlassian.net/browse/LUME-40", status: "A fazer", state: "todo", who: "Ana Souza", author: "Bia Rocha", face: "", ms: Date.now() - 26 * 3600e3, kind: "Tarefa" }, { key: "LUME-37", title: "Revisar textos do onboarding e dos e-mails de boas-vindas para clientes novos", url: "https://example.atlassian.net/browse/LUME-37", status: "Concluído", state: "done", who: "Ana Souza", author: "Caio Lima", face: "", ms: Date.now() - 80 * 3600e3, kind: "História" }], "https://example.atlassian.net/issues/?jql=x"]
        : [[{ key: "acme/app#34", title: "Nova tela de agenda", url: "https://github.com/acme/app/pull/34", status: "your review requested", state: "open", yours: true, who: "bia", ms: Date.now() - 2 * 3600e3, kind: "pr" }, { key: "acme/app#33", title: "Corrige o fuso da agenda", url: "https://github.com/acme/app/pull/33", status: "changes requested", state: "open", yours: true, who: "ana", ms: Date.now() - 5 * 3600e3, kind: "pr" }, { key: "acme/app#30", title: "Filtro por etiqueta", url: "https://github.com/acme/app/pull/30", status: "approved, with conflicts", state: "open", yours: true, who: "ana", ms: Date.now() - 9 * 3600e3, kind: "pr" }, { key: "acme/app#32", title: "Busca nos e-mails", url: "https://github.com/acme/app/pull/32", status: "awaiting review", state: "open", yours: false, who: "ana", ms: Date.now() - 20 * 3600e3, kind: "pr" }, { key: "acme/app#31", title: "Rascunho: cache de fotos", url: "https://github.com/acme/app/pull/31", status: "draft", state: "draft", who: "caio", ms: Date.now() - 50 * 3600e3, kind: "pr" }], "https://github.com/issues?q=x"];
      case "work_item": return a.key.startsWith("LUME")
        ? { key: a.key, title: "Tela de login some no tema escuro", url: "https://example.atlassian.net/browse/" + a.key, status: "Em andamento", state: "doing", kind: "Bug",
            facts: [["type", "Bug"], ["priority", "Alta"], ["assignee", "Ana Souza"], ["reporter", "Bia Rocha"], ["created", String(Date.now() - 5 * 86400e3)], ["updated", String(Date.now() - 3600e3)], ["labels", "login, tema"]],
            body_html: "<p>No tema escuro, o formulário de login fica <b>invisível</b>: texto preto sobre fundo preto.</p><h3>Como reproduzir</h3><ol><li>Ativar o tema escuro</li><li>Sair da conta</li></ol><pre><code>body.dark .login { color: #000 }</code></pre>",
            comments: [{ who: "Caio Lima", ms: Date.now() - 2 * 86400e3, html: "<p>Reproduzi aqui também, no Chrome e no Firefox.</p>" }, { who: "Ana Souza", ms: Date.now() - 3600e3, html: "<p>Corrigindo hoje, PR em seguida.</p>" }],
            links: [{ how: "parent", key: "LUME-30", title: "Tema escuro", state: "doing", url: "" }, { how: "subtask", key: "LUME-43", title: "Ajustar cores do formulário", state: "done", url: "" }, { how: "subtask", key: "LUME-44", title: "Teste visual", state: "todo", url: "" }, { how: "is blocked by", key: "LUME-12", title: "Paleta de cores nova", state: "done", url: "" }],
            checks: [], reviews: [], files: [], avatars: [], labels: [["login", ""], ["tema", ""]], commits: [],
            events: [{ kind: "created", who: "Bia Rocha", ms: Date.now() - 5 * 86400e3, extra: [] }, { kind: "changed", who: "Ana Souza", ms: Date.now() - 3 * 86400e3, extra: ["assignee", "", "Ana Souza"] }, { kind: "changed", who: "Ana Souza", ms: Date.now() - 2 * 3600e3, extra: ["status", "A fazer", "Em andamento"] }] }
        : { key: a.key, title: "Nova tela de agenda", url: "https://github.com/acme/app/pull/34", status: "open", state: "open", kind: "pr",
            facts: [["author", "bia"], ["created", String(Date.now() - 2 * 86400e3)], ["updated", String(Date.now() - 2 * 3600e3)], ["labels", "ui"], ["branch", "agenda-nova → main"], ["changes", "+412 −96"], ["files", "3"], ["commits", "2"], ["assignee", "bia"]],
            body_html: "<p>Troca a agenda pela versão em semana, como no Teams.</p><ul><li>Semana de 5 ou 7 dias</li><li>Arrastar para mudar o horário</li></ul>",
            comments: [{ who: "caio", ms: Date.now() - 86400e3, html: "<p>Testei no Windows, tudo certo.</p>" }],
            links: [],
            checks: [{ name: "test (ubuntu)", state: "success", url: "" }, { name: "test (windows)", state: "success", url: "" }, { name: "lint", state: "failure", url: "" }, { name: "deploy preview", state: "pending", url: "" }],
            reviews: [{ who: "caio", state: "approved", ms: Date.now() - 86400e3, html: "" }, { who: "ana", state: "changes_requested", ms: Date.now() - 3 * 3600e3, html: "<p>Falta o fuso horário no cabeçalho.</p>" }, { who: "mia", state: "pending", ms: 0, html: "" }],
            files: [{ name: "src/agenda/week.rs", status: "added", added: 3, removed: 0, patch: "@@ -0,0 +1,3 @@\\n+pub fn week(days: u8) -> Vec<Day> {\\n+    (0..days).map(Day::new).collect()\\n+}" }, { name: "src/agenda/mod.rs", status: "modified", added: 2, removed: 1, patch: "@@ -10,4 +10,5 @@ use chrono::Local;\\n pub mod day;\\n-pub mod list;\\n+pub mod week;\\n+pub mod drag;\\n pub use day::Day;" }, { name: "ui/agenda.js", status: "modified", added: 102, removed: 36, patch: "" }],
            avatars: [], labels: [["ui", "a2eeef"], ["agenda", "d876e3"], ["bug", "d73a4a"]],
            commits: [{ sha: "a1b2c3d", message: "Agenda em semana: 5 ou 7 dias", who: "bia", ms: Date.now() - 2 * 86400e3 }, { sha: "e4f5a6b", message: "Arrastar para mudar o horário", who: "bia", ms: Date.now() - 30 * 3600e3 }],
            events: [
              { kind: "committed", who: "Bia Rocha", ms: Date.now() - 2 * 86400e3 + 1, extra: ["a1b2c3d", "Agenda em semana: 5 ou 7 dias"] },
              { kind: "labeled", who: "bia", ms: Date.now() - 2 * 86400e3 + 2, extra: ["ui", "a2eeef"] },
              { kind: "labeled", who: "bia", ms: Date.now() - 2 * 86400e3 + 3, extra: ["agenda", "d876e3"] },
              { kind: "review_requested", who: "bia", ms: Date.now() - 2 * 86400e3 + 4, extra: ["mia"] },
              { kind: "assigned", who: "bia", ms: Date.now() - 2 * 86400e3 + 5, extra: ["bia"] },
              { kind: "committed", who: "Bia Rocha", ms: Date.now() - 30 * 3600e3, extra: ["e4f5a6b", "Arrastar para mudar o horário"] },
              { kind: "commented", who: "caio", ms: Date.now() - 86400e3, html: "<p>Testei no Windows, tudo certo.</p>" },
              { kind: "reviewed", who: "caio", state: "approved", ms: Date.now() - 86400e3 + 1, html: "" },
              { kind: "reviewed", who: "ana", state: "changes_requested", ms: Date.now() - 3 * 3600e3, html: "<p>Falta o fuso horário no cabeçalho.</p>" },
              { kind: "cross-referenced", who: "ana", ms: Date.now() - 2 * 3600e3, extra: ["Agenda não mostra o fuso", "acme/app#30", "open", "issue"] },
            ] };
      case "work_save_list": return a.id || "jira-2";
      case "work_github_repos": return ["acme/app", "acme/web"];
      case "music_account": return window.__MUSIC ? { name: "Mia Prado", client: "0123456789abcdef0123456789abcdef" } : null;
      case "player_state": return window.__PLAYER || { available: true, installed: true, days_left: 87, key: false, paired: false, name: "ttuyrmsh (notebook)" };
      case "music_act": return window.__musicAct ? window.__musicAct(a.act) : null;
      case "music_now": if (window.__musicNow) return window.__musicNow();
        return { playing: {"item": {"uri": "spotify:track:1", "kind": "track", "name": "Manhã de segunda", "by": "Ana e os Outros", "cover": null, "url": "https://example.com/s", "ms": 201000}, "playing": true, "at_ms": 74000, "device": {"id": "d1", "name": "Notebook", "kind": "computer", "active": true, "volume": 60}, "shuffle": false, "repeat": "off", "context": "spotify:playlist:1", "liked": true}, next_ms: 60000 };
      case "music_playlists": return [{"uri": "spotify:playlist:1", "kind": "playlist", "name": "Foco", "by": "Mia Prado", "cover": null, "url": "https://example.com/s", "ms": 0}, {"uri": "spotify:playlist:2", "kind": "playlist", "name": "Pra correr", "by": "Mia Prado", "cover": null, "url": "https://example.com/s", "ms": 0}, {"uri": "spotify:playlist:3", "kind": "playlist", "name": "Festa da firma", "by": "Caio Lima", "cover": null, "url": "https://example.com/s", "ms": 0}];
      case "music_songs": return [[{"uri": "spotify:track:1", "kind": "track", "name": "Manhã de segunda", "by": "Ana e os Outros", "cover": null, "url": "https://example.com/s", "ms": 201000}, {"uri": "spotify:track:2", "kind": "track", "name": "Café frio", "by": "Bia Rocha", "cover": null, "url": "https://example.com/s", "ms": 184000}, {"uri": "spotify:track:3", "kind": "track", "name": "Deploy na sexta", "by": "Caio Lima, Ana Souza", "cover": null, "url": "https://example.com/s", "ms": 233000}, {"uri": "spotify:track:4", "kind": "track", "name": "Um título bem comprido que não cabe inteiro na linha", "by": "Bia Rocha", "cover": null, "url": "https://example.com/s", "ms": 305000}], 120];
      case "music_search": return [{"uri": "spotify:track:1", "kind": "track", "name": "Manhã de segunda", "by": "Ana e os Outros", "cover": null, "url": "https://example.com/s", "ms": 201000}, {"uri": "spotify:track:2", "kind": "track", "name": "Café frio", "by": "Bia Rocha", "cover": null, "url": "https://example.com/s", "ms": 184000}, {"uri": "spotify:track:3", "kind": "track", "name": "Deploy na sexta", "by": "Caio Lima, Ana Souza", "cover": null, "url": "https://example.com/s", "ms": 233000}, {"uri": "spotify:playlist:1", "kind": "playlist", "name": "Foco", "by": "Mia Prado", "cover": null, "url": "https://example.com/s", "ms": 0}, {"uri": "spotify:album:1", "kind": "album", "name": "Lado B", "by": "Bia Rocha", "cover": null, "url": "https://example.com/s", "ms": 0}, {"uri": "spotify:artist:1", "kind": "artist", "name": "Bia Rocha", "by": "", "cover": null, "url": "https://example.com/s", "ms": 0}];
      case "music_devices": return [{ id: "d1", name: "Notebook", kind: "computer", active: true, volume: 60 }, { id: "d2", name: "Sala", kind: "speaker", active: false, volume: 30 }];
      case "agents_watch": return true;
      case "term_write": (window.__wrote ||= []).push(a.text); return null;
      case "agent_past": {
        const all = [["p1", "Exportação em PDF sem as margens", "app", 26], ["p2", "Testes da agenda em semana", "web", 50], ["p3", "Trocar o ícone do app", "app", 80]].map(([id, name, dir, h]) => ({ id, name, dir: "/home/mia/" + dir, at: Date.now() - h * 3600e3 }));
        const hits = all.filter((p) => p.name.toLowerCase().includes((a.words || "").toLowerCase()));
        return [hits, a.words ? hits.length : 612];
      }
      case "claude_options": return { answers: { model: "haiku", effort: "", mode: "", no_mcp: true, worktree: false, chrome: false }, sessions: { model: "opus", effort: "high", mode: "", no_mcp: false, worktree: true, chrome: false } };
      case "claude_account": return { key: false, found: true, command: "claude-pessoal --model opus --effort high" };
      case "work_accounts": return { jira: [{ key: "jira:example.atlassian.net:ana@example.com", site: "https://example.atlassian.net", email: "ana@example.com" }], github: [{ login: "ana-empresa" }] };
      case "mail_ask": return ["<p>A Bia pede que revisem a parte de <b>viagens</b> do orçamento de 2027.</p>", "s1"];
      case "mail_saved": return [
        { id: "m1", conversation: "c1", folder: "F-inbox", subject: "Orçamento 2027", sender: "Bia Rocha", email: "bia@example.com", ms: Date.now() - 26 * 3600e3, preview: "Oi, pessoal! Segue a primeira versão do orçamento de 2027.", reminder_ms: Date.now() + 3 * 3600e3 },
        { id: "x9", conversation: "c3", folder: "F-follow", subject: "Visita técnica na quinta", sender: "Caio Lima", email: "caio@example.com", ms: Date.now() - 4 * 86400e3, preview: "Pode ser às 14h?", reminder_ms: null },
      ];
      case "mail_thread": {
        const n = Date.now();
        // a meeting: the invitation, an answer, two updates, the cancellation
        if (a.conversation === "meet") {
          const at = (d, h) => new Date(2027, 0, d, h).getTime(), addr = [{ name: "Mia Prado", email: "mia@example.com" }];
          const one = (id, ago, html, meeting, kw = {}) => Object.assign({ id, mine: false, sender: "Bia Rocha", email: "bia@example.com", ms: n - ago * 3600e3, subject: "Refino semanal", html, to: ["Mia Prado"], cc: [], to_addr: addr, cc_addr: [], attachments: false, read: true, conversation: "meet",
            meeting: Object.assign({ kind: "update", start_ms: at(7, 15), end_ms: at(7, 16), all_day: false, location: "Sala 3", series: false, occurrence: false, outdated: false, before: null, before_location: null, text_changed: false, proposed: null }, meeting) }, kw);
          return [
            one("i1", 9, "<p>Vamos rever o backlog de janeiro.</p>", { kind: "invite", start_ms: at(6, 14), end_ms: at(6, 15), location: "Sala 1", outdated: true }),
            one("i2", 8, "", { kind: "tentative", start_ms: at(6, 14), end_ms: at(6, 15), location: "Sala 1", proposed: [at(7, 15), at(7, 16)] }, { sender: "Caio Lima", email: "caio@example.com" }),
            one("i3", 7, "<p>Vamos rever o backlog de janeiro.</p>", { before: [at(6, 14), at(6, 15)], before_location: "Sala 1", occurrence: true }),
            one("i4", 6, "", { kind: "accepted" }, { mine: true, sender: "Mia Prado", email: "mia@example.com" }),
            one("i5", 5, "<p>Agora o dia todo, com a pauta anexa.</p>", { start_ms: at(7, 0), end_ms: at(9, 0), all_day: true, before: [at(7, 15), at(7, 16)], location: "", before_location: "Sala 3", text_changed: true }),
            one("i6", 1, "<p>Fica para fevereiro.</p>", { kind: "cancelled", series: true }),
          ];
        }
        // a newsletter, laid out by its sender (shown on paper)
        if (a.conversation === "c4") return [{ id: "nl1", mine: false, designed: true, important: true, label: "USO INTERNO", sender: "Boletim Lume", email: "boletim@example.com", ms: n - 26 * 3600e3, subject: "Novidades de dezembro", to: ["Mia Prado"], cc: [], to_addr: [], cc_addr: [], attachments: false, read: true,
          html: '<div style="display:none;max-height:0;overflow:hidden">As melhores dicas para fechar o ano</div><table width="100%" bgcolor="#f0eee6" cellpadding="0" cellspacing="0"><tbody><tr><td align="center" style="padding:24px"><table width="560" bgcolor="#ffffff" cellpadding="0" cellspacing="0" style="border-radius:8px"><tbody><tr><td align="center" style="padding:24px 24px 8px"><span style="font-size:28px;font-weight:bold;color:#5b5fc7">Lume</span><span style="display:none">Lume (tema escuro)</span></td></tr><tr><td style="padding:8px 32px;color:#333;font-size:15px;line-height:22px"><h2 style="margin:0 0 8px;color:#111">Feche o ano com calma</h2>Três dicas para dezembro: revise as metas, celebre o time e tire uns dias de folga.<ul><li>Revise as metas</li><li>Celebre o time</li></ul></td></tr><tr><td align="center" style="padding:16px"><a href="https://example.com" style="background-color:#5b5fc7;color:#ffffff;padding:10px 18px;border-radius:6px;text-decoration:none">Ler mais</a></td></tr><tr><td align="center" style="padding:16px;color:#888;font-size:12px">© 2026 Lume</td></tr></tbody></table></td></tr></tbody></table>' }];
        return [
          { id: "m0#q0", mine: false, quoted: true, sender: "Caio Lima", email: "caio@example.com", ms: n - 50 * 3600e3, html: "<p>Bia, consegue montar o orçamento de 2027 até sexta?</p>", to: ["Bia Rocha"], cc: [], to_addr: [{ name: "Bia Rocha", email: "bia@example.com" }], cc_addr: [], subject: "Orçamento 2027", attachments: false, read: true },
          { id: "m1", mine: false, sender: "Bia Rocha", email: "bia@example.com", ms: n - 26 * 3600e3, html: "<p>Oi, pessoal! Segue a primeira versão do orçamento de 2027.</p><p>Revisem a parte de viagens, por favor.</p>", to: ["Ana Souza", "Mia Prado"], cc: [], to_addr: [{ name: "Ana Souza", email: "ana@example.com" }, { name: "Mia Prado", email: "mia@example.com" }], cc_addr: [{ name: "Caio Lima", email: "caio@example.com" }], subject: "Orçamento 2027", attachments: true, read: true, flagged: true, reminder_ms: Date.now() + 3 * 3600e3, link: "https://outlook.office.com/owa/?ItemID=m1", conversation: "c1", reactions: [{ key: "heart", emoji: "❤️", n: 2, mine: true, who: ["You", "Mia Prado"], mris: ["", "mia@example.com"], picture: null }], files: [{ id: "A1", name: "orcamento-2027.xlsx", kind: "XLSX", size: 48213, url: null, preview: null }, { id: "A2", name: "premissas.pdf", kind: "PDF", size: 1830000, url: null, preview: null }, { id: "A3", name: "obra.jpg", kind: "JPG", size: 210000, url: null, preview: ["data:image/svg+xml,%3Csvg xmlns=%27http://www.w3.org/2000/svg%27 width=%27320%27 height=%27200%27%3E%3Crect width=%27320%27 height=%27200%27 fill=%27%23c8d6e5%27/%3E%3Ccircle cx=%27240%27 cy=%2760%27 r=%2730%27 fill=%27%23feca57%27/%3E%3Cpath d=%27M0 200 L110 90 L200 170 L260 120 L320 180 L320 200Z%27 fill=%27%2310ac84%27/%3E%3C/svg%3E", null] }] },
          { id: "m2", mine: true, sender: "Mia Prado", email: "mia@example.com", ms: n - 25 * 3600e3, html: "<p>Valeu, Bia! Viagens parece ok, mas o item de software subiu muito.</p>", to: ["Bia Rocha", "Ana Souza"], cc: [], to_addr: [{ name: "Ana Souza", email: "ana@example.com" }, { name: "Mia Prado", email: "mia@example.com" }], cc_addr: [{ name: "Caio Lima", email: "caio@example.com" }], subject: "RE: Orçamento 2027", attachments: false, read: true },
          { id: "m3", mine: false, sender: "Ana Souza", email: "ana@example.com", ms: n - 3 * 3600e3, html: "<p>Concordo. Incluí o Caio em cópia, ele tem os contratos.</p>", to: ["Bia Rocha", "Mia Prado"], cc: ["Caio Lima"], to_addr: [{ name: "Ana Souza", email: "ana@example.com" }, { name: "Mia Prado", email: "mia@example.com" }], cc_addr: [{ name: "Caio Lima", email: "caio@example.com" }], subject: "RE: Orçamento 2027", attachments: false, read: true },
          { id: "m4", mine: false, sender: "Bia Rocha", email: "bia@example.com", ms: n - 20 * 60e3, html: "<p>Fechei os números de março, dá uma olhada na aba nova.</p><table><tr><th>Item</th><th>2026</th><th>2027</th></tr><tr><td>Software</td><td>120</td><td>95</td></tr><tr><td>Viagens</td><td>40</td><td>42</td></tr></table><p>Atenciosamente,<br><b>Bia Rocha</b><br>Gerente de produto<br>+55 31 3000-0000</p><p><img src='data:image/svg+xml,%3Csvg xmlns=%27http://www.w3.org/2000/svg%27 width=%27240%27 height=%2760%27%3E%3Crect width=%27240%27 height=%2760%27 fill=%27%235b5fc7%27/%3E%3C/svg%3E' width='240' height='60'></p>", to: ["Ana Souza", "Mia Prado"], cc: ["Caio Lima"], to_addr: [{ name: "Ana Souza", email: "ana@example.com" }, { name: "Mia Prado", email: "mia@example.com" }], cc_addr: [{ name: "Caio Lima", email: "caio@example.com" }], subject: "RE: Orçamento 2027", attachments: false, read: false },
        ];
      }
      case "messages": {
        let all = data.messages[a.conv] || [];
        if (a.after != null) return all.filter((m) => m.id > a.after).slice(0, a.limit);
        if (a.before != null) all = all.filter((m) => m.id < a.before);
        return all.slice(-a.limit);
      }
      case "draft": return { html: a.html, cmid: "echo" + Date.now() };
      case "custom_emoji": return [["cafezinho", "#8a5a3b"], ["deploy", "#2b9b62"], ["smilume", "#5b5fc7"]].map(([n, c], i) => [`${n};0-x-d1-0${i}`, n, "data:image/svg+xml," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect width="20" height="20" rx="4" fill="${c}"/><circle cx="10" cy="10" r="4" fill="white"/></svg>`)]);
      case "emoji_groups": return ["Smilies", "Hand gestures", "People", "Animals", "Food", "Travel and places", "Objects", "Activities", "Symbols"];
      case "emoji_group": return EMOJI;
      case "emoji_find": return EMOJI.filter((e) => e[3].startsWith(a.q) || e[2].toLowerCase().includes(a.q)).slice(0, a.most);
      case "gif_find": {
        if (window.__gifs === "off") return null;
        if (window.__gifs === "error") throw "offline";
        const l = [[200, 150], [200, 260], [200, 200], [200, 112], [200, 180], [200, 240], [200, 140], [200, 200]].map(([w, h], i) => {
          const src = "data:image/svg+xml," + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><rect width="${w}" height="${h}" fill="hsl(${i * 47},55%,65%)"/><circle cx="100" cy="${h / 2}" r="34" fill="#fff"/></svg>`);
          return { full: "Zw" + i, src, title: `GIF ${i + 1}`, width: w, height: h };
        });
        return a.q === "zzz" ? [] : a.q ? l.slice(3) : l;
      }
      case "send": return new Promise(() => {});  // stays "Sending…" in the picture
      case "chat_info": return { pinned: [], members: [["8:orgid:1", "Ana Souza", "Ana Souza"], ["8:orgid:2", "Bibi", "Bia Rocha"], ["8:orgid:3", "Caio Lima", "Caio Lima"]], meeting: a.conv.startsWith("19:meeting"), horizons: [["8:orgid:me", 9e12], ["8:orgid:1", 9e12], ["8:orgid:2", 1]] };
      case "saved_ids": return [];
      case "card_view": return { title: null, cards: [pollCard(null)] };
      case "card_action": return { card: pollCard(a.inputs.selectedAnswers || ""), note: null, changed: false };
      case "meetings_on": return window.__MEETING_ON ? [{ conv: "19:meeting_w@thread.v2", title: "Weekly sync", at: Date.now() - 120e3, on: true }] : [];
      // Teams' own pictures for a group, public
      case "group_picture_choices": return ["Beetle", "Unicorn", "DogFace", "ThinkingFace", "GlobeShowingEuropeAfrica", "Teamwork", "NurtureGrowth", "FosteringInnovation", "HoldingMagic", "Partnership", "HandsFormingHeartShape", "ScreamingMegaphone", "MultitaskingOctopus", "BuoyTheBeachGuard", "MagicBunny", "Research", "ThingsGoneWrong", "Camera", "Calendar", "Rocket", "Cup", "Notification", "Boombox", "Heart"].map((f) => [f, f, `https://teams.public.onecdn.static.microsoft/evergreen-assets/illustrations/tfw/groupchatavatar/120/${f}.png`]);
      case "code_langs": return [["plaintext", "Plain text"], ["json", "JSON"], ["ruby", "Ruby"], ["yaml", "YAML"]];
      // roughly what code.rs says
      case "code_colors": return a.lang === "plaintext" ? [] : [...a.text.matchAll(/(#.*)|("[^"\\n]*")|\\b(def|end|if|return)\\b|\\b([A-Z]\\w*|\\w+(?=\\())/g)].map((m) => [m.index, m.index + m[0].length, "hljs-" + (m[1] ? "comment" : m[2] ? "string" : m[3] ? "keyword" : "function")]);
      case "shared": return [
        { file: true, name: "layout-v2.fig", url: "https://example.com/f", who: "Caio Lima", time: new Date(Date.now() - 3600e3).toISOString(), msg: "31" },
        { file: false, name: "https://example.com/tema-escuro", url: "https://example.com/tema-escuro", who: "Ana Souza", time: new Date(Date.now() - 86400e3).toISOString(), msg: "30" },
      ];
      case "around": return [];
      case "privates": return a.conv === "19:design@thread.v2" ? [{ id: 1, ts: Date.now() - 600e3, role: "claude", markdown: "", html: "<p><strong>Summary: The last 8 messages</strong></p><ul><li>A nova tela de chats saiu; a lista ficou mais leve.</li><li>Limite de memória combinado: 250 MB com tudo ligado.</li><li>Em aberto: ajustar o espaçamento entre as bolhas (Bia).</li></ul>" }] : [];
      // frames: none at first; the "frame" scene asks for its demo
      case "frames": {
        if (!a.demo) return [];
        const d = data.messages["19:design@thread.v2"];
        return [{ id: 1, conv: a.conv, first: d[8].id, last: d[10].id, session: "s", sent: "", created: 0 }];
      }
      case "frame_lines": return [
        { id: 2, frame: 1, ts: Date.now() - 50e3, role: "me", markdown: "", html: "<p>O que a Bia está pedindo aqui?</p>" },
        { id: 3, frame: 1, ts: Date.now() - 40e3, role: "claude", markdown: "", html: "<p>Ela responde que o limite combinado é <strong>250 MB com tudo ligado</strong> e pede para <strong>ajustar o espaçamento entre as bolhas</strong>. Proponho responder assim:</p>" },
        { id: 4, frame: 1, ts: Date.now() - 40e3, role: "draft", markdown: "", html: "<p>Valeu, Bia! Ajusto o espaçamento hoje e te aviso.</p>" },
      ];
      case "frame_open": return { id: 9, conv: a.conv, first: a.msg, last: a.msg, session: "", sent: "", created: Date.now() };
      case "frame_span": case "frame_close": return null;
      case "storage": {
        // made-up days: chats since 2023 (the first months already gone), e-mail since 2025
        const today = Math.floor(Date.now() / 86400e3);
        const series = (from, perDay, goneBefore) => {
          const out = [];
          for (let d = from; d <= today; d++) {
            const wk = new Date(d * 86400e3).getUTCDay();
            if (wk === 0 || wk === 6) continue;
            const b = Math.round(perDay * (0.6 + 0.8 * Math.abs(Math.sin(d * 0.37))) * (1 + (d - from) / 900));
            out.push([d, d < goneBefore ? 0 : b, b]);
          }
          return out;
        };
        return { keep: { chat_days: 0, mail_days: 0, chat_mb: 0, mail_mb: 0, history: true }, file: 298e6, parts: [["chats", 236e6], ["mail", 52e6], ["calendar", 0.6e6], ["other", 0.3e6], ["free", 8e6]], browser: 1.9e9, browser_cache: 1.4e9, pictures: 5.2e6,
          chats: { days: series(today - 1310, 150e3, today - 1100), scale: 1.45 }, mail: { days: series(today - 655, 70e3, 0), scale: 1.3 } };
      }
      case "storage_keep": return { messages: 0, mails: 0 };
      case "frame_say": return { kind: "say", row: { id: 20, frame: a.id, ts: Date.now(), role: "me", markdown: a.text, html: "<p>" + a.text + "</p>" } };
      case "frame_answer": case "mail_frame_answer": return new Promise(() => {});  // stays "reading" in the picture
      case "frame_stop": return true;
      case "frame_progress": return [{tool: "Read", detail: "billing.rb"}, {tool: "Grep", detail: "leitura_anterior"}, {tool: "Bash", detail: "Run the invoice specs"}, {tool: "mcp__metabase__run_query", detail: "select id from faturas limit 5"}];
      case "rewrites": return [[0, "Rewrite, clearer"], [1, "Shorten"], [2, "More formal"], [3, "More casual"], [4, "Translate to English"], [5, "Translate to Portuguese"]];
      case "mail_sync": return { changed: false, done: true };
      case "mris_by_email": return Object.fromEntries(a.emails.filter((e) => e.endsWith("@example.com")).map((e, i) => [e, "8:orgid:" + (i + 1)]));
      case "presence": return Object.fromEntries(a.mris.map((m, i) => [m, { availability: ["Available", "Busy", "Away"][i % 3], activity: ["Available", "InAMeeting", "Away"][i % 3], note: i === 0 ? "De férias até 5/1 🌴" : null, out_of_office: i === 1 }]));
      case "profile_more": return { office: "Lume Centro", city: "Belo Horizonte, MG", phones: ["+55 31 3000-0000"], mobile: null, hours: { start: "08:00", end: "17:00", days: ["monday"], zone: "America/Sao_Paulo" }, reports: 0, chain: [{ mri: "8:orgid:9", name: "Caio Lima", job: "Diretor", department: "Diretoria", reports: 42 }, { mri: "8:orgid:2", name: "Bia Rocha", job: "Gerente de produto", department: "Design", reports: 8 }] };
      case "profile": return { mri: a.mri, name: "Ana Souza", email: "ana@example.com", job: "Product designer", department: "Design", company: "Lume", guest: false, external: a.mri === "8:ext", presence: { availability: "Available", activity: "Available", note: "De férias até 5/1 🌴", out_of_office: false } };
      case "people_search": return [{ mri: "8:orgid:ana", name: "Ana Souza", detail: "Product designer", email: "ana@example.com" }, { mri: "8:orgid:4", name: "Ana Paula Reis", detail: "ana.reis@example.com", email: "ana.reis@example.com" }];
      case "statuses": return [["Available", "Available"], ["Busy", "Busy"], ["Do not disturb", "DoNotDisturb"], ["Be right back", "BeRightBack"], ["Appear away", "Away"], ["Appear offline", "Offline"]];
      case "saved_list": {
        const d = data.messages["19:design@thread.v2"];
        const day = (n) => new Date(Date.now() + n * 864e5).toISOString().slice(0, 10);
        return [
          { conv: "19:design@thread.v2", title: "Design review", id: String(d[2].id), saved_ms: Date.now() - 864e5, due: day(-1), row: d[2] },
          { conv: "19:design@thread.v2", title: "Design review", id: String(d[1].id), saved_ms: Date.now() - 2 * 864e5, due: day(0), row: d[1] },
          { conv: "19:design@thread.v2", title: "Design review", id: String(d[7].id), saved_ms: Date.now() - 3600e3, due: null, row: d[7] },
        ];
      }
      case "activity_list": {
        const d = data.messages["19:design@thread.v2"], now = (window.__t0 ??= Date.now());
        const a = (o) => ({ id: String(o.at_ms), sub: "", conv: "19:design@thread.v2", msg: String(d[4].id), title: "Design review", name: "Ana Souza", count: 1, preview: "Vou testar no meu notebook à tarde.", read: true, emoji: null, picture: null, start_ms: null, event: null, ...o });
        return { seen_ms: now - 7200e3, items: [
          a({ at_ms: now - 600e3, kind: "mention", sub: "person", msg: String(d[11].id), name: "Bia Rocha", preview: "Ana Souza, 250 MB com tudo ligado", read: false }),
          a({ at_ms: now - 1500e3, kind: "reaction", sub: "heart", emoji: "❤️", conv: "19:ana_me@unq.gbl.spaces", title: "Ana Souza", preview: "Combinado, te mando até amanhã", read: false }),
          a({ at_ms: now - 3000e3, kind: "reaction", sub: "like", emoji: "👍", name: "Caio Lima", count: 3, read: false }),
          a({ at_ms: now - 3 * 3600e3, kind: "mention", sub: "everyone", name: "Caio Lima", preview: "Todos", title: "Weekly sync", conv: "19:meeting_x@thread.v2" }),
          a({ at_ms: now - 26 * 3600e3, kind: "meeting", sub: "privateMeetingCreated", name: "Ana Souza", conv: null, msg: null, title: null, preview: "Pré-refino", event: "e5", start_ms: now + 864e5 }),
          a({ at_ms: now - 30 * 3600e3, kind: "meeting", sub: "privateMeetingCanceled", name: "Davi Prado", conv: null, msg: null, title: null, preview: "Cancelled: Consulta", event: "x" }),
          ...Array.from({ length: 12 }, (_, i) => a({ at_ms: now - (48 + i * 7) * 3600e3, kind: "reaction", sub: "laugh", emoji: "😆", name: ["Eva Lins", "Bia Rocha", "Caio Lima"][i % 3] })),
        ] };
      }
      case "reminders_list": return [
        { item_id: "1", conv: "19:design@thread.v2", title: "Design review", id: "1", sender: "Bia Rocha", preview: "Ficou ótimo, só ajustaria o espaçamento entre as bolhas.", due_ms: Date.now() - 3600e3, done_ms: 0 },
        { item_id: "2", conv: "19:ana_me@unq.gbl.spaces", title: "Ana Souza", id: "2", sender: "Ana Souza", preview: "Me lembra de revisar o contrato", due_ms: Date.now() + 864e5, done_ms: 0 },
      ];
      case "scheduled_list": return [{ id: "s1", conv: "19:design@thread.v2", at_ms: Date.now() + 864e5, html: "<p>Bom dia! Saiu a versão nova 🎉</p>" }];
      case "calls_list_unused": return [
        { incoming: true, state: "missed", group: false, name: "Caio Lima", mri: "8:orgid:3", thread: null, start_ms: Date.now() - 1800e3, seconds: null },
        { incoming: false, state: "accepted", group: false, name: "Ana Souza", mri: "8:orgid:1", thread: null, start_ms: Date.now() - 864e5, seconds: 754 },
        { incoming: true, state: "accepted", group: true, name: "Weekly sync", mri: null, thread: "19:meeting_x@thread.v2", start_ms: Date.now() - 3 * 864e5, seconds: 2710 },
      ];
      // a search: the week's events again, and the same some months back
      case "mail_signatures": {
        const esc = (x) => String(x || "").replace(/&/g, "&amp;").replace(/</g, "&lt;");
        const card = (c) => `<div style="font-family:Segoe UI,Helvetica,Arial,sans-serif;font-size:10pt;color:#374151"><span style="font-size:12pt;font-weight:bold;color:${c.color}">${esc(c.name)}</span><br>${[c.role, c.company].filter(Boolean).map(esc).join(" · ")}<br>${[c.phone, c.email, c.site].filter(Boolean).map((x) => `<a style="color:${c.color};text-decoration:none">${esc(x)}</a>`).join(" | ")}</div>`;
        if (a.act === "list") return { names: ["Trabalho", "Curta"], new: "Trabalho", reply: "Curta" };
        if (a.act === "get") return card({ name: "Ana Souza", role: "Engenheira de dados", company: "Acme", phone: "+55 31 99999-0000", email: "ana@example.com", site: "example.com", color: "#0a66c2" });
        if (a.act === "card") return card(a.card);
        return null;
      }
      case "outlook_settings": {
        const day = 864e5, start = new Date(); start.setHours(8, 0, 0, 0);
        return {
          auto_reply: { state: "scheduled", start_ms: +start + 13 * day, end_ms: +start + 17 * day + 10 * 3600e3, outside: "contacts", inside_html: "<p>Estou de férias até dia 8. Para urgências, fale com a Bia.</p>", outside_html: "" },
          mail: { mark_read: "shown", mark_read_secs: 0, read_receipts: "never", newest_on_top: true, after_move: "next", focused_inbox: true, undo_send_secs: 10, empty_deleted_on_exit: false },
          categories: [["Lume", 7], ["Projeto Mia", 4], ["Urgente", 0], ["Financeiro", 3], ["Leitura", 8], ["Sem cor", -1]].map(([name, color], i) => ({ id: "c" + i, name, color })),
          rules: [
            { id: "r1", priority: 1, name: "Avisos do sistema", enabled: true, description: "Se a mensagem: vier de avisos@example.com\\nFaça o seguinte: mover a mensagem para a pasta 'Alertas'" },
            { id: "r2", priority: 2, name: "Projeto Lume", enabled: true, description: "Se a mensagem: incluir 'Lume' no assunto\\nFaça o seguinte: atribuir a categoria 'Lume'" },
            { id: "r3", priority: 3, name: "Boletins", enabled: false, description: "Se a mensagem: vier de boletim@example.com\\nFaça o seguinte: marcar como lida" },
          ],
          junk: { enabled: true, trusted_only: false, contacts_trusted: false, safe_senders: ["example.com", "ana@example.com", "bia@example.com", "caio@example.com"], blocked_senders: ["promo@example.net"] },
          calendar: { meeting_minutes: 30, reminder_minutes: 15, reminders: true, online_meeting_always: false, week_start: 0, work_start: 480, work_end: 1080, work_days: 62, show_week_numbers: false, events_from_email: true, delete_answered: true, decline_when_busy: false, keep_declined: false },
          errors: [],
        };
      }
      case "outlook_set": return null;
      case "outlook_rule": return null;
      case "teams_settings": return { read_receipts: true, previews: false, compact: false, mute_all: false, urgent: true, sounds: true, notify_preview: true, in_meetings: false, chat: true, mentions: "banner", reactions: "feed" };
      case "teams_set": return null;
      case "teams_choose": return null;
      case "outlook_new_rule": return null;
      case "mail_rename_folder": return null;
      case "mail_storage": return { used: 36.3e9, quota: 106.3e9, warn: 105.2e9, folders: [["Arquivo Morto", 31.3e9, 45537], ["Caixa de Entrada", 2.4e9, 10719], ["Itens Enviados", 1.7e9, 2367], ["Projetos", 0.42e9, 812], ["Erros", 0.18e9, 1503], ["Acompanhar", 0.06e9, 97], ["Rascunhos", 0.01e9, 12], ["Itens Excluídos", 0.008e9, 40], ["Lixo", 0.002e9, 9]] };
      case "mail_headers": return [["Received", "from mx.example.com by mail.example.com; Wed, 23 Dec 2026 07:48:00 +0000"], ["From", "Bia Rocha <bia@example.com>"], ["To", "Mia Prado <mia@example.com>"], ["Subject", "Orçamento 2027"], ["Authentication-Results", "spf=pass; dkim=pass; dmarc=pass"]];
      case "mail_save_eml": return "/home/mia/Downloads/Orçamento 2027.eml";
      case "outlook_category": return a.act === "add" ? "c-new" : null;
      case "agenda_find": {
        const now = Date.now();
        const week = await invoke("agenda", { fromMs: now - 3 * 864e5, toMs: now + 11 * 864e5 });
        const ago = week.map((e) => ({ ...e, id: e.id + "-old", start_ms: e.start_ms - 120 * 864e5, end_ms: e.end_ms - 120 * 864e5 }));
        const w = a.words.toLowerCase();
        return [...week, ...ago].filter((e) => [e.subject, e.location, e.organizer].some((x) => x && String(x).toLowerCase().includes(w)));
      }
      case "agenda": {
        const today = new Date(); today.setHours(0, 0, 0, 0);
        const off = Math.round((today.getTime() - a.fromMs) / 864e5);
        const at = (d, h, m) => { const t = new Date(a.fromMs + (d + off) * 864e5); t.setHours(h, m, 0, 0); return t.getTime(); };
        const now = new Date(); const live = now.getHours();
        // scrolled on: the weeks after the first two have a meeting or two
        const later = [];
        for (let d = a.fromMs > +now ? 0 : 14; a.fromMs + d * 864e5 < a.toMs; d++) {
          const s = new Date(a.fromMs + d * 864e5); s.setHours(10, 0, 0, 0);
          if ([1, 2].includes(s.getDay())) later.push({ id: "w" + (+s), subject: "Weekly sync", start_ms: +s, end_ms: +s + 18e5, all_day: false, cancelled: false, show_as: "busy", response: "accepted", organizer: "Caio Lima", location: "Microsoft Teams", join_url: "https://example.com/j", chat: null, web_link: null, attendees: 6, people: [], guests: [], recurring: true, preview: "" });
        }
        const g = [["Caio Lima", "caio@example.com", "accepted"], ["Ana Souza", "ana@example.com", "accepted"], ["Bia Rocha", "bia@example.com", "none"], ["Davi Prado", "davi@example.com", "tentativelyAccepted"], ["Eva Lins", "eva@example.com", "declined"]];
        if (a.fromMs > +now) return later;
        return [...later,
          { id: "e0", subject: "Biblioteca de componentes", start_ms: at(0, live, 0), end_ms: at(0, live + 1, 0), all_day: false, cancelled: false, show_as: "busy", response: "accepted", organizer: "Ana Souza", location: "Microsoft Teams Meeting; Sala Economia", join_url: "https://example.com/j", chat: "19:meeting_x@thread.v2", web_link: "https://example.com/o", attendees: 5, people: [], guests: g, recurring: false, preview: "" },
          { id: "e4", subject: "Férias do Caio", start_ms: Date.parse(new Date(at(1, 0, 0)).toISOString().slice(0, 10) + "T00:00:00Z") + 864e5, end_ms: Date.parse(new Date(at(1, 0, 0)).toISOString().slice(0, 10) + "T00:00:00Z") + 2 * 864e5, all_day: true, cancelled: false, show_as: "free", response: "none", organizer: "Caio Lima", location: "", join_url: null, chat: null, web_link: null, attendees: 9, people: [], guests: [], recurring: false, preview: "" },
          { id: "e5", subject: "Pré-refino", start_ms: at(1, 10, 0), end_ms: at(1, 11, 0), all_day: false, cancelled: false, show_as: "busy", response: "accepted", organizer: "Ana Souza", location: "Microsoft Teams Meeting", join_url: "https://example.com/j", chat: null, web_link: null, attendees: 4, people: [], guests: g.slice(0, 4), recurring: true, preview: "Reunião do Microsoft Teams. Ingressar: https://example.com/meet/123 ID da reunião: 229 899 885 195 Senha: abc123. Pauta: revisar as histórias da sprint, estimativas e riscos." },
          { id: "e7", subject: "Daily", start_ms: at(1, 9, 0), end_ms: at(1, 9, 15), all_day: false, cancelled: true, show_as: "free", response: "none", organizer: "Ana Souza", location: "Microsoft Teams Meeting", join_url: "https://example.com/j", chat: null, web_link: null, attendees: 4, people: [], guests: [], recurring: true, preview: "" },
          { id: "e6", subject: "Consulta", start_ms: at(1, 13, 0), end_ms: at(1, 15, 30), all_day: false, cancelled: false, show_as: "tentative", response: "none", organizer: "Davi Prado", location: "Microsoft Teams Meeting", join_url: "https://example.com/j", chat: null, web_link: null, attendees: 2, people: [], guests: [], recurring: false, preview: "" },
          { id: "e1", subject: "Weekly sync", start_ms: at(0, 10, 0), end_ms: at(0, 10, 30), all_day: false, cancelled: false, show_as: "busy", response: "accepted", organizer: "Caio Lima", location: "Microsoft Teams", join_url: "https://example.com/j", chat: "19:meeting_x@thread.v2", web_link: "https://example.com/o", attendees: 6, people: [], preview: "" },
          { id: "e2", subject: "Design review", start_ms: at(1, 14, 0), end_ms: at(1, 15, 0), all_day: false, cancelled: false, show_as: "tentative", response: "none", organizer: "Ana Souza", location: "Sala 3", join_url: null, chat: null, web_link: null, attendees: 4, people: [], preview: "" },
          { id: "e3", subject: "Planejamento Q1", start_ms: at(3, 9, 0), end_ms: at(3, 11, 0), all_day: false, cancelled: false, show_as: "busy", response: "organizer", organizer: "You", location: "Microsoft Teams", join_url: "https://example.com/j", chat: null, web_link: null, attendees: 9, people: [], preview: "" },
        ];
      }
      case "search": {
        const all = Object.entries(data.messages).flatMap(([conv, ms]) => ms.map((row) => ({ conv, title: data.chats.find((c) => c.id === conv).title, row })));
        const w = a.q.toLowerCase();
        const hits = all.filter((h) => !h.row.event && h.row.html.toLowerCase().includes(w)).reverse();
        return a.server ? { hits: hits.slice(0, 1), total: 7 } : { hits, total: hits.length };
      }
      case "sections": return [
        { id: "fav", name: "Favorites", kind: "favorites", sort: "custom", unread: false, items: ["19:ana_me@unq.gbl.spaces"] },
        { id: "proj", name: "Projeto Lume", kind: "user", sort: "recent", unread: false, items: ["19:design@thread.v2", "19:meeting_x@thread.v2"] },
        { id: "recent", name: "Chats", kind: "recent", sort: "recent", unread: false, items: [] },
      ];
      case "mail_search": return [
        { conversation: "S1", subject: "Orçamento 2027", people: ["Bia Rocha"], emails: ["bia@example.com"], ms: Date.now() - 3600e3, count: 4, unread: 0, notice: false, preview: "Fechei os números de março", attachments: true, flagged: false, important: false, focused: true, mine: false, categories: [], folder: "F-inbox" },
        { conversation: "S2", subject: "Visita técnica na quinta", people: ["Caio Lima"], emails: ["caio@example.com"], ms: Date.now() - 3 * 86400e3, count: 2, unread: 0, notice: false, preview: "Pode ser às 14h?", attachments: false, flagged: false, important: false, focused: true, mine: true, categories: [], folder: "F-follow" },
      ];
      case "mail_signature": return { name: "Mia", html: '<div><b>Mia Prado</b></div><div>Design · Exemplo Ltda.</div><img src="data:image/svg+xml;base64,' + btoa('<svg xmlns="http://www.w3.org/2000/svg" width="160" height="36"><rect width="160" height="36" rx="6" fill="#5b5fc7"/><text x="14" y="24" font-size="16" fill="#fff" font-family="sans-serif">exemplo</text></svg>') + '">' };
      case "mail_people": return [{ name: "Ana Souza", email: "ana@example.com" }, { name: "Ana Lima", email: "analima@example.com" }];
      default: return null;
    }
  };
  window.__TAURI__ = { core: { invoke }, event: { listen: async (n, h) => { (handlers[n] = handlers[n] || []).push(h); } } };
})();
"""

# extra scenes, after the main one: --scene NAME
SCENES = {
    # Spotify: what comes next opened over the buttons, the library in the middle
    "music": """
(async () => {
  window.__MUSIC = true;
  closeMention();
  musicOpen.add("spotify:playlist:1");
  await loadMusic();
  await new Promise((r) => setTimeout(r, 300));
  return true;
})()
""",
    # the whole desk: Claude Code sessions by folder on the left, one of them in
    # the middle (what it says is made up too), the day, the tasks and the music on the right
    "agents": """
(async () => {
  closeMention();
  setContext(null);
  $("compose").innerHTML = "";
  $("compose").dispatchEvent(new Event("input"));
  window.__MUSIC = true;
  agentsHere = true;
  await loadMusic();
  const at = (min) => Date.now() - min * 60e3;
  const row = (id, state, name, dir, min, kw) => ({ id, state, name, dir: "/home/mia/" + dir, at: at(min), why: "", place: "here", term: id, from: null, how: { model: "Opus 5.6", effort: "medium", account: "mia@example.com" }, ...kw });
  window.__emit("agents", [
    row("t1", "busy", "Desenvolver · LUME-42", "app", 1, { from: { kind: "jira", key: "LUME-42", title: "Tela de login some no tema escuro" } }),
    row("t2", "waiting", "Revisar · acme/app#34", "app", 4, { why: "permission prompt", from: { kind: "pr", key: "acme/app#34", title: "Nova tela de agenda" } }),
    row("t3", "idle", "Exportar orçamento em PDF", "web", 22, { how: { model: "Sonnet 5.6", effort: "high", account: "mia@example.com" } }),
    row("t4", "busy", "Textos do site novo", "site", 9),
  ]);
  // Claude Code's colours on a dark ground and on a light one
  const [asked, gone, added] = termDark() ? ["5;237", "5;52", "5;22"] : ["5;254", "2;255;215;215", "2;210;244;214"];
  const say = [
    `\\x1b[48;${asked}m\\x1b[1m > \\x1b[22mDesenvolva LUME-42: leia o que pede, faça a mudança e teste. \\x1b[0m`, "",
    "\\x1b[37m●\\x1b[0m O formulário de login usa uma cor fixa. Vou trocar pela do tema.", "",
    "\\x1b[32m●\\x1b[0m \\x1b[1mRead\\x1b[0m(src/login/form.css)", "  \\x1b[2m⎿  Read 64 lines\\x1b[0m", "",
    "\\x1b[32m●\\x1b[0m \\x1b[1mUpdate\\x1b[0m(src/login/form.css)", "  \\x1b[2m⎿  Added 2 lines, removed 2 lines\\x1b[0m",
    "     \\x1b[2m12\\x1b[0m    .login-form {",
    `     \\x1b[2m13\\x1b[0m \\x1b[48;${gone}m-    color: #000;                      \\x1b[0m`, `     \\x1b[2m14\\x1b[0m \\x1b[48;${gone}m-    background: #000;                 \\x1b[0m`,
    `     \\x1b[2m13\\x1b[0m \\x1b[48;${added}m+    color: var(--ink);                \\x1b[0m`, `     \\x1b[2m14\\x1b[0m \\x1b[48;${added}m+    background: var(--card);          \\x1b[0m`,
    "     \\x1b[2m15\\x1b[0m    }", "",
    "\\x1b[32m●\\x1b[0m \\x1b[1mBash\\x1b[0m(npm test -- login)", "  \\x1b[2m⎿  24 passed\\x1b[0m", "",
    "\\x1b[37m●\\x1b[0m Os testes passam. Falta conferir nos dois temas.", "",
    "\\x1b[38;5;173m✻ Conferindo o tema escuro…\\x1b[0m \\x1b[2m(48s · esc to interrupt)\\x1b[0m",
  ];
  window.__TAURI__.core.Channel ||= class {};
  const one = await openTerm("Desenvolver · LUME-42", "/home/mia/app", async () => "t1");
  one.term.write(say.join("\\r\\n") + "\\x1b[?25l");
  one.term.options.fontSize = 16;
  one.fit.fit();
  for (const [k, v] of [["agents", 325], ["chats", 262], ["tasks", 270], ["music", 200]]) document.documentElement.style.setProperty(`--${k}-h`, v + "px");
  toggleSec("agents:/home/mia/site", true);
  await new Promise((r) => setTimeout(r, 400));
  return true;
})()
""",
    # the bot's poll, before voting (--js 'pollVote()' to vote too)
    "poll": """
(async () => {
  closeMention();
  document.querySelector('[data-id="19:meeting_x@thread.v2"]').click();
  await new Promise((r) => setTimeout(r, 400));
  window.pollVote = async () => {
    document.querySelector('.botcard input[value="t"]').click();
    [...document.querySelectorAll(".botcard .cardbtn")].find((b) => b.textContent === "Submit").click();
    await new Promise((r) => setTimeout(r, 200));
    return true;
  };
  return true;
})()
""",
    # a Jira issue's card under its link, as app_cards.rs lays it out (made up)
    "appcard": """
(() => {
  const piece = (kind, more) => ({ space: "default", rule: false, id: null, hidden: false, align: "left", act: null, kind, ...more });
  const text = (html, more) => piece("text", { html: "<p>" + html + "</p>", size: "default", bold: false, subtle: false, color: "default", lines: 2, ...more });
  const box = (width, items, more) => piece("box", { items, width, middle: "center", back: null, min_height: null, ...more });
  const pic = "data:image/svg+xml," + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" rx="1" fill="#5b5fc7"/></svg>');
  const button = (title, positive) => ({ title, positive, act: null });
  const m = msgs.filter((x) => !x.mine && x.html).pop();
  m.html = '<p>essa é com você? <a href="https://example.com/browse/LUME-12">https://example.com/browse/LUME-12</a></p>';
  m.app_cards = [{ app: "Jira", icon: pic, body: [
    piece("columns", { columns: [
      box("34px", [piece("image", { src: pic, alt: "", size: "medium", width: 30, height: 30, person: false })]),
      box("stretch", [text('<a href="https://example.com/browse/LUME-12">LUME-12: Lista de chats mais leve</a>', { bold: true }), text("Assigned to Ana Souza", { size: "small", subtle: true, space: "none" })]),
    ] }),
    piece("columns", { space: "small", columns: [box("auto", [text("<b>Baixa</b>", { size: "small" })]), box("auto", [text("|", { size: "small" })], { space: "small" }), box("auto", [text("<b>PENDENTE</b>", { size: "small" })], { space: "small" })] }),
    piece("columns", { space: "medium", columns: [box("stretch", [piece("buttons", { buttons: [button("Comment", true), button("Edit", false)] })]), box("auto", [piece("buttons", { buttons: [button("Notify", false)] })])] }),
  ] }];
  redrawMsg(m);
  return true;
})()
""",
    # the first sign-in (nobody signed in yet): the code and its QR code
    # (the real one for login.microsoft.com/device, as qr_code gives it)
    "welcome": """
(() => {
  $("welcome").hidden = false;
  $("welcome-url").textContent = "login.microsoft.com/device";
  $("welcome-key").textContent = "K7PQ2XWN9";
  $("welcome-qr").replaceChildren(qrSvg(29, "QR"));
  $("welcome-code").hidden = false;
  return true;
})()
""".replace("QR", "1111111001011100100100111111110000010110100111111001000001101110100010111010110010111011011101000011111000100101110110111010101100100111001011101100000100010010000111010000011111111010101010101010111111100000000011111101100100000000101010100001001111011000100101101000010100011010011100100110111111111101000110010110111000011000101100111100111100101100101011100000110000100101110101101101001001000111001001100000100010101001000101010110001100000100110011011100101001100111101110101101111001011011001010011101010001110011011001001011110100000011010001101001001011110010110000011010100101100110000111101111100000000000010101100100010001011111111110011110101101101011011100000100010011011101000110111011101011110010010011111000110111010000001101100100110111101110101110101000001001110011000001001110101110111110001011111110100101001101111100011"),
    # the login is over (the organization's sign-in frequency)
    "relogin": '(async () => { window.__TTUYRMSH_BROWSER__ = true; window.__emit("login", true); await new Promise((r) => setTimeout(r, 200)); return true; })()',
    # a meeting's call started: the bar across the top
    "meetbar": 'meetingsOn.set("19:meeting_w@thread.v2", { conv: "19:meeting_w@thread.v2", title: "Weekly sync", at: Date.now() - 120e3, on: true }); drawMeetbar()',
    # a meeting in the call pane: eleven people, ten cameras (nine come in), made up
    "call": """
(async () => {
  callOn = { title: "Weekly sync", since: Date.now() - 754e3, muted: true, camera: false, sharing: false, silent: false, hand: false, lobby: [], people: [], speaking: [], clip: {}, focus: null, step: "" };
  const names = ["Ana Souza", "Bia Lima", "Caio Prado", "Davi Reis", "Eva Nunes", "Fábio Melo", "Gil Rocha", "Helena Dias", "Igor Paz", "Júlia Sá", "Léo Braga"];
  const people = names.map((name, i) => ({ mri: "8:orgid:p" + i, name, camera: i < 10, line: i < 9 ? String(i + 2) : null, screen: null }));
  window.__emit("call", { type: "people", people });
  const c = document.createElement("canvas");
  [c.width, c.height] = [360, 202];
  const g = c.getContext("2d");
  for (let i = 0; i < 9; i++) {
    const sky = g.createLinearGradient(0, 0, 0, 202);
    sky.addColorStop(0, `hsl(${i * 40},45%,62%)`); sky.addColorStop(1, `hsl(${i * 40 + 30},40%,30%)`);
    g.fillStyle = sky; g.fillRect(0, 0, 360, 202);
    g.fillStyle = `hsl(${20 + i * 3},45%,${35 + i * 4}%)`;
    g.beginPath(); g.arc(180, 85, 42, 0, 7); g.fill();
    g.beginPath(); g.ellipse(180, 210, 90, 72, 0, 0, 7); g.fill();
    window.__emit("call", { type: "picture", line: String(i + 2), jpeg: c.toDataURL("image/jpeg").split(",")[1] });
  }
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""",
    # microphones off, hands up, who speaks, a reaction; then each one's menu
    **{"callpeople" + k: """
(async () => {
  startCall({ title: "Weekly sync", muted: false, camera: false });
  window.__emit("call", { type: "step", text: "in the meeting" });
  const p = (n, name, more) => ({ mri: "8:orgid:p" + n, name, camera: false, line: null, screen: null, muted: false, hand: null, spotlight: false, ...more });
  window.__emit("call", { type: "people", people: [p(0, "Ana Souza", { hand: 7 }), p(1, "Bia Lima", { muted: true }), p(2, "Caio Prado", { muted: true, hand: 3 }), p(3, "Davi Reis", { spotlight: %s })] });
  window.__emit("call", { type: "speaking", who: ["8:orgid:p0"] });
  window.__emit("call", { type: "reaction", who: "8:orgid:p1", name: "heart" });
  window.__emit("call", { type: "hand", up: %s });
  window.__emit("call", { type: "sound", on: false });
  await new Promise((r) => setTimeout(r, 900));
  %s
  return true;
})()
""" % v for k, v in {"": ("false", "true", ""), "-react": ("false", "false", 'document.getElementById("call-react").click();'), "-who": ("true", "false", """document.querySelector('.call-tile[data-key="8:orgid:p0"]').dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 1100, clientY: 200 }));""")}.items()},
    # someone calls us, and a 1:1 call under way
    "ring": """
(async () => {
  callCan = true;
  drawCallButton();
  window.__emit("ring", { id: 1, name: "Ana Souza", mri: "8:orgid:p0", video: false, conv: null });
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""",
    # the arrows' menus: made-up devices, as the call tells them
    **{"callmenu-" + k: """
(async () => {
  startCall({ title: "Weekly sync", muted: false, camera: true, sharing: %s });
  window.__emit("call", { type: "step", text: "in the meeting" });
  document.getElementById("call-%s-more").click();
  await new Promise((r) => setTimeout(r, 50));
  window.__emit("call", { type: "devices", microphone: "", speaker: "Headset Pro", camera: "Webcam", picker: %s,
    microphones: [{ id: "", name: "Built-in Microphone" }, { id: "Built-in Microphone", name: "Built-in Microphone" }, { id: "Headset Pro", name: "Headset Pro" }],
    speakers: [{ id: "", name: "Speakers" }, { id: "Speakers", name: "Speakers" }, { id: "Headset Pro", name: "Headset Pro" }, { id: "x", name: "A display with quite a long name, HDMI / DisplayPort 3 Output" }],
    cameras: [{ id: "Webcam", name: "Webcam" }, { id: "USB Camera", name: "USB Camera" }],
    screens: [{ id: "1", name: "" }, { id: "2", name: "" }], windows: [{ id: "7", name: "Quarterly plan.odt" }] });
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""" % v for k, v in {"mic": ("false", "mic", "true"), "sound": ("false", "sound", "true"), "cam": ("false", "cam", "true"), "share": ("true", "share", "true"), "windows": ("false", "share", "false")}.items()},
    # a clip of ours in the camera's place
    "callclip": """
(async () => {
  startCall({ title: "Weekly sync", muted: true });
  window.__emit("call", { type: "step", text: "in the meeting" });
  window.__emit("call", { type: "people", people: [{ mri: "8:orgid:p0", name: "Ana Souza", camera: false, line: null, screen: null, muted: false, hand: null, spotlight: false }] });
  await clipPlay("camera", "dancinha.gif");
  window.__emit("call", { type: "playing", picture: true, sound: false });
  const c = Object.assign(document.createElement("canvas"), { width: 320, height: 180 }), d = c.getContext("2d");
  d.fillStyle = "#5b5fc7"; d.fillRect(0, 0, 320, 180); d.fillStyle = "#fff4ce"; d.arc(160, 90, 50, 0, 7); d.fill();
  window.__emit("call", { type: "picture", line: "me", jpeg: c.toDataURL("image/jpeg").split(",")[1] });
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""",
    "callone": """
(async () => {
  callCan = true;
  startCall({ title: "Ana Souza", person: "8:orgid:p0", muted: false, people: [{ mri: "8:orgid:p0", name: "Ana Souza" }] });
  window.__emit("call", { type: "step", text: "ringing" });
  window.__emit("ring", { id: 2, name: "Bia Lima", mri: "8:orgid:p1", video: false, conv: null });
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""",
    # a 1:1 with both cameras on
    "callonecam": """
(async () => {
  startCall({ title: "Ana Souza", person: "8:orgid:p0", muted: false, people: [{ mri: "8:orgid:p0", name: "Ana Souza" }] });
  window.__emit("call", { type: "step", text: "in the call" });
  window.__emit("call", { type: "camera", on: true });
  window.__emit("call", { type: "people", people: [{ mri: "8:orgid:p0", name: "Ana Souza", camera: true, line: "1", screen: null, muted: false, hand: null, spotlight: false }] });
  for (const [line, color] of [["me", "#5b5fc7"], ["1", "#237b4b"]]) {
    const c = Object.assign(document.createElement("canvas"), { width: 320, height: 180 }), d = c.getContext("2d");
    d.fillStyle = color; d.fillRect(0, 0, 320, 180); d.fillStyle = "#fff4ce"; d.arc(160, 90, 50, 0, 7); d.fill();
    window.__emit("call", { type: "picture", line, jpeg: c.toDataURL("image/jpeg").split(",")[1] });
  }
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""",
    # a group's picture: Teams' "Change avatar"
    "grouppic": 'groupPicture(current)',
    # a poll, made by hand as Polls' dialog
    "newpoll": """
(() => {
  pollDialog(current);
  const d = document.querySelector(".poll-dialog");
  const set = (i, v) => { i.value = v; i.dispatchEvent(new Event("input")); };
  set(d.querySelector(".poll-q"), "Onde almoçamos sexta?");
  d.querySelector(".poll-add").click();
  const o = d.querySelectorAll(".poll-opt input");
  set(o[0], "Japonês"); set(o[1], "Pizza"); set(o[2], "Self-service");
  document.activeElement.blur();
  return true;
})()
""",
    "frame": """
(async () => {
  closeMention();
  frames = await invoke("frames", { conv: current.id, demo: true });
  privates = privates.concat(await invoke("frame_lines"));
  feet.clear();
  refreshFrames();
  const box = $("messages");
  box.scrollTop = box.scrollHeight;
  return true;
})()
""",
    "frameask": """
(async () => {
  closeMention();
  await openFrame(msgs[msgs.length - 2]);
  const foot = feet.get(9);
  foot.querySelector("textarea").value = "Qual limite ela citou?";
  frameAsk(frames[0], foot);
  await new Promise((r) => setTimeout(r, 100));
  const box = $("messages");
  box.scrollTop = box.scrollHeight;
  return true;
})()
""",
    "sectionmenu": """
(async () => {
  closeMention();
  const more = document.querySelector('[data-sec="proj"] .more');
  more.style.display = "inline-flex"; // as under the mouse
  more.click();
  return true;
})()
""",
    "chatmenu": """
(async () => {
  closeMention();
  const li = document.querySelector('[data-id="19:caio_me@unq.gbl.spaces"]');
  const r = li.getBoundingClientRect();
  li.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.left + 120, clientY: r.top + 20 }));
  await new Promise((r) => setTimeout(r, 100));
  return true;
})()
""",
    "code": """
(async () => {
  closeMention();
  setContext(null);
  localStorage.codeLang = "ruby";
  setEditor("<div>Com o <code>limite</code> novo fica assim:</div>");
  const c = $("compose");
  c.focus();
  putCaret(c.lastChild);
  codeBlock();
  document.execCommand("insertText", false, "def limite(tudo)  # em MB");
  for (const l of ["  tudo ? 250 : Config.fetch(\\"limite\\")", "end"]) {
    document.execCommand("insertLineBreak");
    document.execCommand("insertText", false, l);
  }
  await new Promise((r) => setTimeout(r, 300));
  return true;
})()
""",
    "pasted": """
(async () => {
  closeMention();
  setContext(null);
  setEditor("");
  $("compose").focus();
  document.execCommand("insertText", false, "Ficou assim: ");
  const src = document.querySelector(".body img.pic").getAttribute("src");
  putPasted([{ path: "/x/tela.png", name: "tela.png", image: true, src }, { path: "/x/notas.txt", name: "notas.txt", image: false }]);
  document.execCommand("insertText", false, " o que acham?");
  await new Promise((r) => setTimeout(r, 300));
  return true;
})()
""",
    "drop": """
(async () => { closeMention(); window.__emit("tauri://drag-enter", { paths: ["/x/tela.png"], position: { x: 1, y: 1 } }); return true; })()
""",
    "format": """
(async () => {
  closeMention();
  setContext(null);
  if ($("fmt").hidden) $("fmt-toggle").click();
  setEditor('<h2>Semana</h2><p>tudo <span class="fc-5">certo</span> com a <span class="hl-3">meta</span>, <span class="fc-1 hl-6">menos</span> <span class="fs-large fc-7">uma</span> <span class="fs-small">(pequena)</span></p><p class="ind-1">com recuo</p><hr>');
  const c = $("compose");
  c.focus();
  putCaret(c.lastChild);
  run(() => insertTable(2, 3));
  [...document.querySelectorAll(".fbtn")][window.__btn || 7].click();
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""",
    "emoji": """
(async () => { closeMention(); $("emoji-btn").click(); await new Promise((r) => setTimeout(r, 1500)); return true; })()
""",
    "gifs": """
(async () => { closeMention(); $("emoji-btn").click(); await new Promise((r) => setTimeout(r, 500)); document.querySelectorAll(".emoji-kinds button")[1].click(); await new Promise((r) => setTimeout(r, 700)); return true; })()
""",
    "emojihint": """
(async () => {
  closeMention(); setContext(null); setEditor(""); $("compose").focus();
  document.execCommand("insertText", false, ":smi");
  await new Promise((r) => setTimeout(r, 1000));
  return true;
})()
""",
    "shared": """
(async () => {
  closeMention();
  document.getElementById("tab-shared").click();
  await new Promise((r) => setTimeout(r, 100));
  return true;
})()
""",
    "search": """
(async () => {
  closeMention();
  const s = document.getElementById("search");
  s.value = "memória";
  s.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", ctrlKey: true, bubbles: true }));
  await new Promise((r) => setTimeout(r, 200));
  return true;
})()
""",
    "saved": """
(async () => { closeMention(); showSide("saved"); await new Promise((r) => setTimeout(r, 150)); document.querySelector(".sv").click(); await new Promise((r) => setTimeout(r, 300)); return true; })()
""",
    "mentions": """
(async () => { closeMention(); showSide("mentions"); await new Promise((r) => setTimeout(r, 150)); return true; })()
""",
    # an e-mail folder open in the list, with a thread open
    "mail": """
(async () => {
  closeMention();
  await new Promise((r) => setTimeout(r, 1800));
  { const h = document.querySelector('[data-sec="mail:F-inbox"]'); if (h.classList.contains('shut')) h.click(); }
  await new Promise((r) => setTimeout(r, 300));
  document.querySelector("#mail-list .chat.mail").click();
  await new Promise((r) => setTimeout(r, 300));
  return true;
})()
""",
    # a meeting's e-mails: when it is and what each one changed
    "mail-meeting": """
(async () => {
  closeMention();
  await new Promise((r) => setTimeout(r, 1800));
  await openThread({ conversation: "meet", subject: "Refino semanal", people: ["Bia Rocha"], emails: ["bia@example.com"], ms: Date.now(), count: 6, unread: 0, categories: [] }, "F-inbox");
  await new Promise((r) => setTimeout(r, 300));
  return true;
})()
""",
    "activity": """
(async () => {
  closeMention();
  // an agent that finished and one that waits, a meeting soon, a task that moved
  const at = (min) => Date.now() - min * 60e3;
  const row = (id, state, name, dir, kw) => ({ id, state, name, dir: "/home/mia/" + dir, at: at(1), why: "", place: "here", term: id, from: null, how: {}, ...kw });
  window.__emit("agents", [row("t1", "busy", "Exportar orçamento em PDF", "web"), row("t2", "busy", "Revisar · acme/app#34", "app")]);
  window.__emit("agents", [row("t1", "busy", "Exportar orçamento em PDF", "web"), row("t2", "waiting", "Revisar · acme/app#34", "app", { why: "permission prompt", from: { kind: "pr", key: "acme/app#34", title: "" } })]);
  agentNotice(agentRows[0], false, true);
  window.__emit("meeting_soon", { id: "e5", subject: "Pré-refino", start_ms: Date.now() + 14 * 60e3 });
  const l = workLists[0], rows = workRows.get(l.id).rows;
  noticeWork(l, rows.map((r, i) => (i ? r : { ...r, status: "To do" })), rows, true);
  for (let i = 0; i < 20 && !mailUnread().length; i++) await new Promise((r) => setTimeout(r, 200));
  $("bell").click();
  await new Promise((r) => setTimeout(r, 150));
  return true;
})()
""",
    "reminders": """
(async () => { closeMention(); showPanel("reminders"); await new Promise((r) => setTimeout(r, 150)); return true; })()
""",
    "settings": """
(async () => { closeMention(); openSettings("look"); return true; })()
""",
    "update": """
(async () => { closeMention(); window.__NEW = true; updSet({ status: await invoke("update_status") }); openSettings("about"); return true; })()
""",
    "notify": """
(async () => { closeMention(); openSettings("chats"); return true; })()
""",
    "me": """
(async () => { closeMention(); window.__TTUYRMSH_MYNAME__ = "Mia Prado"; $("me").click(); await new Promise((r) => setTimeout(r, 200)); document.querySelector("#menu .mi").dispatchEvent(new MouseEvent("mouseenter")); return true; })()
""",
    "listmore": """
(async () => { closeMention(); $("list-more").click(); return true; })()
""",
    "rowmenu": """
(async () => { closeMention(); chatMenu(chats.find((c) => c.kind === "notes"), document.querySelector(".chat .more") || $("list-more")); await new Promise((r) => setTimeout(r, 100)); [...document.querySelectorAll("#menu .mi")].find((b) => b.querySelector(".chev")).dispatchEvent(new MouseEvent("mouseenter")); return true; })()
""",
    "top": """
(async () => { closeMention(); $("msgs").parentElement.scrollTop = 0; return true; })()
""",
    "event": """
(async () => { closeMention(); await new Promise((r) => setTimeout(r, 200)); openDetail(agenda.events.find((e) => e.id === "e5")); return true; })()
""",
    "profile": """
(async () => { closeMention(); profileCard("8:orgid:1"); await new Promise((r) => setTimeout(r, 150)); return true; })()
""",
    "newchat": """
(async () => {
  closeMention();
  newChat();
  await new Promise((r) => setTimeout(r, 50));
  await new Promise((r) => setTimeout(r, 100));
  const i = document.querySelector("#to-bar .to-field input");
  i.value = "ana";
  i.dispatchEvent(new Event("input"));
  await new Promise((r) => setTimeout(r, 400));
  return true;
})()
""",
    "claude": """
(async () => {
  closeMention();
  setContext(null);
  document.getElementById("claude-btn").click();
  await new Promise((r) => setTimeout(r, 150));
  return true;
})()
""",
    "meeting": """
(async () => { closeMention(); newMeeting(); await new Promise((r) => setTimeout(r, 100)); return true; })()
""",
    "filter": """
(async () => {
  closeMention();
  document.querySelector('#chips [data-f="unread"]').click();
  document.getElementById("filter-btn").click();
  document.getElementById("filter").value = "#des";
  document.querySelector('#chips [data-f="unread"]').click();
  drawChats();
  return true;
})()
""",
}

SCENE = """
(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  await wait(300);
  document.querySelector('[data-id="19:design@thread.v2"]').click();
  await wait(300);
  const c = document.getElementById("compose");
  c.focus();
  document.execCommand("insertText", false, "Ajusto hoje 👍");
  c.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
  await wait(200);
  window.__emit("typing", { conv: "19:design@thread.v2", name: "Ana Souza", still: true });
  const bia = [...document.querySelectorAll(".msg")].filter((r) => r.textContent.includes("espaçamento")).pop();
  setContext("reply", bia.msg);
  document.getElementById("fmt-toggle").click();
  c.focus();
  document.execCommand("insertText", false, "E sobre o tema escuro, ");
  document.execCommand("bold");
  document.execCommand("insertText", false, "alguém");
  document.execCommand("bold");
  document.execCommand("insertText", false, " já viu? @b");
  c.dispatchEvent(new Event("input"));
  return true;
})()
"""


def chrome(profile, w, h):
    proc = subprocess.Popen(
        ["/usr/bin/google-chrome", "--headless=new", f"--user-data-dir={profile}", "--remote-debugging-address=127.0.0.1",
         "--remote-debugging-port=0", "--no-first-run", "--hide-scrollbars", f"--window-size={w},{h}", "about:blank"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(200):
        try:
            port = open(os.path.join(profile, "DevToolsActivePort")).read().split()[0]
            break
        except (FileNotFoundError, IndexError):
            time.sleep(0.05)
    tabs = json.load(urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list"))
    ws = WS(next(t for t in tabs if t["type"] == "page")["webSocketDebuggerUrl"])
    ws.call("Page.enable")
    return proc, ws


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--width", type=int, default=1500)
    ap.add_argument("--height", type=int, default=860)
    ap.add_argument("--scene", choices=sorted(SCENES))
    ap.add_argument("--lang", choices=["en", "pt", "es"], default="en")
    ap.add_argument("--theme", choices=["light", "dark"], default="light")
    ap.add_argument("--no-agenda", action="store_true", help="without the calendar pane (as Teams' chat)")
    ap.add_argument("--clip", help="x0,y0,x1,y1: only this part")
    ap.add_argument("--js", help="more script to run after the scene")
    ap.add_argument("--mouse", help="x,y: the mouse there (hover), or x,y,click")
    ap.add_argument("--scale", type=float, default=1, help="pixels per CSS pixel in the picture")
    ap.add_argument("--words", help="a JSON file of {made-up words: others}: the fixtures in another language (site/words-en.json)")
    a = ap.parse_args()
    # longest first: a sentence before the words in it
    words = sorted(json.load(open(a.words)).items(), key=lambda w: -len(w[0])) if a.words else []

    def said(js):
        for x, y in words:
            js = js.replace(x, y)
        return js

    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *args):
            pass

        # made-up photos: Ana and a group have one, the others don't
        def do_GET(self):
            if not self.path.startswith("/photo/"):
                return super().do_GET()
            if not self.path.endswith(("/ana", "/1", "/ana@example.com", "/group")):
                return self.send_error(404)
            hue = 170 if self.path.endswith("/group") else 25
            svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" fill="hsl({hue},60%,70%)"/>'
                   f'<circle cx="32" cy="25" r="12" fill="hsl({hue},40%,30%)"/><ellipse cx="32" cy="60" rx="23" ry="20" fill="hsl({hue},40%,30%)"/></svg>').encode()
            self.send_response(200)
            self.send_header("Content-Type", "image/svg+xml")
            self.send_header("Content-Length", str(len(svg)))
            self.end_headers()
            self.wfile.write(svg)
    handler = functools.partial(Quiet, directory=UI)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    now = int(time.time() * 1000)
    chats, messages = fixtures(now)
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
        proc, ws = chrome(profile, a.width, a.height)
        try:
            ws.call("Page.addScriptToEvaluateOnNewDocument", {"source": "window.__errs = []; addEventListener('error', (e) => __errs.push(e.message + ' at ' + e.lineno)); addEventListener('unhandledrejection', (e) => __errs.push(String((e.reason && e.reason.stack) || e.reason)));\n" + f"localStorage.setItem('agenda', '{0 if a.no_agenda else 1}'); localStorage.setItem('lang', '{a.lang}'); localStorage.setItem('theme', '{a.theme}');\n" + said(MOCK.replace("__DATA__", json.dumps({"chats": chats, "messages": messages}, ensure_ascii=False)))})
            ws.call("Page.navigate", {"url": f"http://127.0.0.1:{server.server_port}/index.html"})
            time.sleep(1)
            ws.js(said(SCENE))
            time.sleep(0.5)
            if a.scene:
                ws.js(said(SCENES[a.scene]))
                time.sleep(0.3)
            if a.js:
                r = ws.js(a.js)
                if r is not None and r is not True:
                    print("js:", r, file=sys.stderr)
                time.sleep(0.3)
            if a.mouse:
                x, y, *click = a.mouse.split(",")
                ws.call("Input.dispatchMouseEvent", {"type": "mouseMoved", "x": float(x), "y": float(y)})
                if click:
                    for t in ("mousePressed", "mouseReleased"):
                        ws.call("Input.dispatchMouseEvent", {"type": t, "x": float(x), "y": float(y), "button": "left", "clickCount": 1})
                time.sleep(0.4)
            errs = ws.js("window.__errs")
            if errs:
                print("page errors:", *errs, sep="\n  ", file=sys.stderr)
            x0, y0, x1, y1 = map(int, a.clip.split(",")) if a.clip else (0, 0, *ws.js("[innerWidth, innerHeight]"))
            p = {"format": "png", "clip": {"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0, "scale": a.scale}}
            shot = ws.call("Page.captureScreenshot", p)
            open(a.out, "wb").write(base64.b64decode(shot["result"]["data"]))
            print(a.out)
        finally:
            proc.terminate()
            proc.wait(timeout=10)
            server.shutdown()


if __name__ == "__main__":
    main()
