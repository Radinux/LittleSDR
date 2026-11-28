# LittleSDR Server (à venir)

Le moteur LittleSDR en récepteur partagé, sur un Raspberry Pi ou un PC près de l'antenne :
l'app (et plus tard un navigateur) s'y connecte par le réseau.

Ce qui est prévu :

- **Le nœud** : le moteur en service, n'importe quel récepteur qu'il gère (RTL-SDR, Airspy,
  HackRF, SoapySDR…), une image prête à flasher et une page de configuration, appairage avec
  l'app par QR code.
- **Le protocole** : un waterfall calculé une fois pour tous, l'audio démodulé et compressé
  (Opus) pour chaque auditeur, les décodeurs (DAB+, ADS-B, FT8, M17…) qui tournent en continu
  et publient leurs résultats ; l'IQ complet en réseau local.
- **Sans redirection de ports** : connexion sortante vers un relais.
- **Un annuaire** des nœuds publics, sur une carte.

Rien n'est encore écrit : ce dossier réserve la place dans l'arborescence.
