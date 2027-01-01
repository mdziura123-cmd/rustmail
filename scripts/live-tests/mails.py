"""Wiadomości próbne do testów z prawdziwym serwerem (docs/TESTY_SERWER.md). Użycie: mails.py KATALOG"""
import os, random, sys
from email.header import Header
from email.message import EmailMessage
from email.mime.multipart import MIMEMultipart
from email.mime.text import MIMEText
from email.mime.application import MIMEApplication
from email.mime.image import MIMEImage
from email.mime.message import MIMEMessage
from email.policy import SMTP
random.seed(1)
D = os.path.join(sys.argv[1], '')
big=lambda n:random.randbytes(n)
i=0
def w(m):
    global i
    for k,v in (('From','Ala <ala@x.pl>'),('To','jan@rmtest.pl'),('Subject',Header('Zażółć','utf-8').encode()+' %d'%i),('Date','Fri, 01 Jan 2027 10:00:00 +0100'),('Message-ID','<m%d@x.pl>'%i)): m[k]=v
    open(D+'%02d.eml'%i,'wb').write(m.as_bytes(policy=SMTP)); i+=1
def em(): 
    m=EmailMessage(policy=SMTP); m.set_content('Cześć, zażółć gęślą jaźń\n'*5); return m
m=em(); m.add_alternative('<p>Cześć <b>ąę</b></p>',subtype='html'); m.add_attachment(big(300000),maintype='application',subtype='pdf',filename='Umowa łódź "ważna".pdf'); m.add_attachment('treść;1\n'*50,filename='dane.csv'); w(m)
m=em(); m.add_alternative('<p>x<img src="cid:a1"></p>',subtype='html'); m.get_payload()[1].add_related(big(200000),maintype='image',subtype='png',cid='<a1>'); m.add_attachment(big(5000),maintype='image',subtype='jpeg',filename='bardzo '+'długa '*30+'nazwa.jpg'); w(m)
o=MIMEMultipart('mixed'); a=MIMEMultipart('alternative'); a.attach(MIMEText('Łódź latin2\n','plain','iso-8859-2')); a.attach(MIMEText('<b>Łódź</b>','html','windows-1250')); o.attach(a); p=MIMEApplication(big(200000),name='stary.zip'); o.attach(p); o.attach(MIMEText('stopka listy')); w(o)
inner=em(); inner['Subject']='w środku'; inner.add_attachment(big(1000),maintype='application',subtype='zip',filename='w.zip')
o=MIMEMultipart('mixed'); o.attach(MIMEText('Przekazuję')); o.attach(MIMEMessage(inner)); x=MIMEApplication(big(180000)); x['Content-Disposition']='attachment'; o.attach(x); w(o)
o=MIMEMultipart('mixed'); h=MIMEText('<p>plik</p>'*9000,'html','utf-8'); h.add_header('Content-Disposition','attachment',filename='strona.html'); o.attach(h); o.attach(MIMEText('dopiero teraz treść','plain','utf-8')); o.attach(MIMEApplication(big(150000),Name='=?UTF-8?B?xYLDs2TFugo=?=')); w(o)
o=MIMEMultipart('signed',protocol='application/pgp-signature'); o.attach(MIMEText('podpisane')); o.attach(MIMEApplication(big(200000),'pgp-signature')); w(o)
m=em(); w(m)
o=MIMEMultipart('mixed'); o.attach(MIMEApplication(big(300000),name='a.bin')); w(o)
m=EmailMessage(policy=SMTP); m.set_content(big(300000),maintype='application',subtype='pdf',filename='sam.pdf'); w(m)
o=MIMEMultipart('report'); o.attach(MIMEText('')); o.attach(MIMEApplication(big(300000),name='r.bin')); w(o)
b=b'From: a@x.pl\r\nTo: b@x.pl\r\nSubject: bez MIME-Version\r\nContent-Type: multipart/mixed; boundary=q\r\n\r\npreambula\r\n--q\r\n\r\nTekst bez naglowka\r\n--q\r\nContent-Type: image/png; name*=UTF-8\'\'zdj%C4%99cie.png\r\nContent-Transfer-Encoding: base64\r\n\r\n'+b'QUJD'*60000+b'\r\n--q--\r\n'
open(D+'50.eml','wb').write(b)
# długi tekst
m=EmailMessage(policy=SMTP); m.set_content('Długi wiersz ąę '*20000); m.add_alternative('<p>'+'Długi ąę '*20000+'</p>',subtype='html'); w(m)
