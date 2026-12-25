# API simulée de la fraîcheur du dépôt : sert web/dist. Usage : python3 web/tests/mock/dmock.py 8765 [frais|perime|sans-synchro|viewer]
import http.server, json, os, sys, datetime
DIST=os.path.join(os.path.dirname(__file__),'..','..','dist')
SC=sys.argv[2] if len(sys.argv)>2 else 'frais'
now=datetime.datetime.now(datetime.timezone.utc)
age=3600*3 if SC=='perime' else 240
date=(now-datetime.timedelta(seconds=age)).isoformat()
STATE={'revision':{'sha':'e54139c0a1b2c3d4e5f60718293a4b5c6d7e8f90','court':'e54139c','sujet':'feat: ajoute la stack deployer/ui','date':date,'date_source':'commit','cible':'6f1c2a'},
 'age_secondes':age,'seuil_secondes':900,'perime':SC=='perime',
 'synchro':{'disponible':SC not in('sans-synchro',),'raison':None if SC!='sans-synchro' else "DEPLOY_GITSYNC_URL n'est pas défini : aucun webhook de synchronisation immédiate n'est configuré",'cible':'http://git-sync:8080' if SC!='sans-synchro' else None}}
CALLS=[]
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(s,*a,**k): super().__init__(*a,directory=DIST,**k)
    def log_message(s,*a): pass
    def j(s,o,code=200):
        b=json.dumps(o).encode(); s.send_response(code); s.send_header('Content-Type','application/json'); s.send_header('Content-Length',str(len(b))); s.end_headers(); s.wfile.write(b)
    def do_POST(s):
        if s.path=='/api/depot/synchroniser' and s.headers.get('X-Requested-With')=='deployer':
            CALLS.append(1); return s.j({'ok':True})
        s.j({'code':'x','message':'refusé'},400)
    def do_GET(s):
        if s.path=='/api/me': return s.j({'identity':{'subject':'dev','name':'Dev','email':None,'groups':[]},'role':'viewer' if SC=='viewer' else 'operator'})
        if s.path=='/api/depot': return s.j(STATE)
        if s.path=='/_calls': return s.j({'n':len(CALLS)})
        if s.path.startswith('/api/'): return s.j([],200)
        if '.' not in s.path.split('/')[-1] and not s.path.startswith('/assets'): s.path='/index.html'
        return super().do_GET()
http.server.ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
