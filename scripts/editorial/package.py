#!/usr/bin/env python3
"""Prepare local editorial data for the existing OpenCLIs dataset publisher.
No upload, signing, registry mutations or package installation happens here.
"""
import argparse, hashlib, html, json, re
from pathlib import Path


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--catalog',type=Path,default=Path(__file__).resolve().parents[2]/'tui/content/editorial.json')
    parser.add_argument('--version',required=True)
    parser.add_argument('--output',type=Path,required=True)
    args=parser.parse_args()
    if not re.fullmatch(r'\d+\.\d+\.\d+',args.version):parser.error('version must be x.y.z')
    raw=args.catalog.read_bytes()
    if len(raw)>256*1024:parser.error('catalog exceeds256KiB')
    data=json.loads(raw)
    if data.get('schema')!='ox.editorial.v1' or not isinstance(data.get('articles'),list) or len(data['articles'])>64:parser.error('invalid catalog')
    seen=set()
    for article in data['articles']:
        key=(article['id'],article['locale'])
        if key in seen:parser.error('duplicate localized article')
        seen.add(key)
        if article['kind']=='release' and (not article.get('releases') or any(not re.fullmatch('[a-f0-9]{64}',x) for x in article['releases'])):parser.error('release articles require exact installed painter SHA256 values')
    args.output.mkdir(parents=True,exist_ok=False)
    (args.output/'content').mkdir()
    (args.output/'content/index.json').write_bytes(raw)
    manifest={'name':'ox-editorial','kind':'dataset','version':args.version,'repo':'monolex/OSOX','description':'OX release notes and practical guides','dataset':{'file':'ox-editorial.tar.gz','format':'tar.gz','entrypoint':'index','data_version':args.version,'schema_version':'ox.editorial.v1','files':{'index':{'path':'index.json','media_type':'application/json','role':'editorial-index'}}}}
    (args.output/'openclis.json').write_text(json.dumps(manifest,indent=2)+'\n')
    (args.output/'provenance.json').write_text(json.dumps({'catalog_sha256':hashlib.sha256(raw).hexdigest(),'articles':len(data['articles']),'publisher':'existing OpenCLIs publish-dataset.sh','remote_effects':False},indent=2)+'\n')
    sections=[]
    for a in data['articles']:
        sections.append('<article><h2>'+html.escape(a['title'])+'</h2><p>'+html.escape(a['locale']+' / '+', '.join(a['products']))+'</p><pre>'+html.escape(a['body'])+'</pre></article>')
    (args.output/'review.html').write_text('<!doctype html><html lang="en"><meta charset="utf-8"><title>OX editorial source review</title><style>body{max-width:74ch;margin:3em auto;padding:1em;font:16px/1.7 system-ui}article{margin-bottom:3em}pre{white-space:pre-wrap;font:inherit}</style><h1>OX editorial source review</h1>'+''.join(sections))
    print(json.dumps({'manifest':str(args.output/'openclis.json'),'source':str(args.output/'content'),'articles':len(data['articles']),'remote_effects':False}))

if __name__=='__main__':main()
