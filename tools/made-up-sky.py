"""A made-up star field around M42 for the test colors_from_the_stars, as Siril's own
star lists (NOMAD for finding the place, Gaia for the colors): python3 made-up-sky.py <folder>"""
import math, os, random, sys
os.chdir(sys.argv[1])
random.seed(5); L=[]
def T(c): return 5040/(.4929+.5092*c-.0353*c*c)
while len(L)<5000:
    ra=random.uniform(81.8,85.8); dec=random.uniform(-7,-3.8)
    g=13.6+math.log10(max(random.random(),1e-5))/0.35
    c=min(max(random.gauss(.95,.35),-.1),2.4)
    L.append((ra,dec,g,c))
open("stars.csv","w").write("ra,dec,g,bp,rp\n"+"".join(f"{r:.7f},{d:.7f},{g:.4f},{g+.4*c:.4f},{g-.6*c:.4f}\n" for r,d,g,c in L))
open("cat.csv","w").write("ra,dec,pmra,pmdec,mag,bmag,teff\n"+"".join(f"{r:.7f},{d:.7f},0,0,{g:.4f},{g+.4*c:.4f},{'' if random.random()<.15 else round(T(c))}\n" for r,d,g,c in L))
open("nomad.csv","w").write("ra,dec,pmra,pmdec,mag,bmag\n"+"".join(f"{r:.7f},{d:.7f},0,0,{g:.4f},{g+.79*c:.4f}\n" for r,d,g,c in L))
