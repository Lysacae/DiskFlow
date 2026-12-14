# DiskFlow

DiskFlow est un analyseur de disque pour Windows. Il lit un disque choisi, classe ce qu’il trouve, isole ce qui est risqué à supprimer, et envoie le reste à la corbeille.

La version affichée est **0.1.0.02**. L’installeur demande les droits administrateur : sans eux, une partie des dossiers reste illisible. La version portable `DiskFlow.exe` se lance sans installation.

## Choisir un disque

En haut, chaque disque est une jauge.

- La lettre est affichée sans les deux-points.
- Le type indiqué est SSD, HDD, Réseau ou Amovible.
- La ligne du dessous est l’espace occupé sur l’espace total.
- Le contour bleu est le disque sélectionné pour la prochaine analyse.
- Le contour vert fluo est le disque qui vient d’être analysé. Il reste vert même si un autre disque est sélectionné.

**Analyser** lance la lecture. La fenêtre reste utilisable pendant le parcours. **Annuler** l’arrête. À la fin, un son bref confirme que le résultat est prêt.

La ligne de résultats commence par la lettre du disque lu, puis le nombre de fichiers, de dossiers et le volume parcouru. Elle sépare aussi trois masses isolées : Système, Microsoft et Sensible. Si une partie du disque est restée inaccessible, une note l’indique.

## Lire la liste

Les pastilles au-dessus de la liste filtrent par famille :

| Pastille | Contenu |
| --- | --- |
| Tout | L’arborescence du disque, dossier par dossier |
| Images, Vidéos, Audio, Documents, Archives | Les fichiers de ce type, tout disque confondu |
| Exécutables | Programmes, installeurs et scripts |
| Désinstalleurs | `uninstall.exe`, `unins000.exe` et les noms du même genre |
| Protégés | Éléments système, Microsoft ou sensibles |

Dans **Tout**, le fil d’Ariane en haut de la liste permet de remonter. Un double-clic ouvre un dossier, ou lance un fichier avec le programme Windows associé.

La barre d’outils de la liste propose :

- **Éléments masqués** pour afficher les fichiers cachés.
- Le tri par taille, nom ou extension.
- **Filtrer** : chemin, taille minimale, taille maximale, nom, et date d’utilisation ou de modification.
- **Ouvrir le dossier** ouvre l’emplacement dans l’Explorateur.
- **Doublons** liste les fichiers de plus de 1 Mo qui ont le même nom et la même taille. La liste suit l’onglet ouvert : Images ne montre que les images, et ainsi de suite. Tout garde chaque type dans sa section. La bulle s’agrandit par la poignée en bas à droite. **Supprimer** envoie la copie choisie à la corbeille. La plus récente est marquée Conservé.
- **Tout supprimer (n)** apparaît dès que plusieurs cases sont cochées. Il envoie toute la sélection à la corbeille après confirmation.

La touche Suppr agit sur les cases cochées, ou sur l’élément sélectionné s’il n’y en a qu’un.

## Détails et aperçu

Le panneau de droite montre le nom, l’extension, la taille, la date, la protection et le chemin. L’aperçu affiche les images, lit les fichiers audio courants (mp3, wav, flac, ogg, m4a) et une grande partie des vidéos, y compris mkv, avi et mov quand Windows peut décoder l’image. Les formats qu’il ne peut pas lire restent en miniature.

La poignée en diagonale, en bas à droite de l’aperçu, change sa hauteur.

**Ouvrir** entre dans le dossier. **Lancer** démarre le fichier. **Supprimer** ne concerne que l’élément affiché.

## Ce qui est protégé

DiskFlow marque chaque élément avant d’autoriser une suppression.

- **Libre** : peut partir à la corbeille après confirmation.
- **Système** : Windows, `ProgramData`, la corbeille, la restauration, et les racines `Program Files` et `Program Files (x86)`. Le contenu de Program Files, lui, reste sélectionnable. `pagefile.sys`, `hiberfil.sys` et `swapfile.sys` sont aussi système.
- **Sensible** : clés, portefeuilles, `.env`, dossiers `.ssh`, et profils de navigateurs.
- **Microsoft** : dossiers dont le chemin passe par `Microsoft` ou `WindowsApps`.

Un élément système ne se coche pas et ne se supprime pas. Le menu à trois barres, à gauche des boutons de la fenêtre, contient **Mode non sécurisé**. Une fois activé, le bouton devient rouge et les éléments système deviennent cochables et supprimables. Le mode redemande une confirmation. Le nettoyage automatique, lui, continue d’ignorer le système, Microsoft et les fichiers sensibles.

Deux éléments ne partent jamais, même dans ce mode : la racine du disque, et DiskFlow lui-même.

Une suppression de fichier sensible ou d’un dossier Microsoft demande une seconde confirmation. Rien n’est effacé définitivement : Windows le place dans la corbeille.

## Export et dossiers ignorés

**Exporter** écrit le résultat de l’analyse dans un fichier CSV : chemin, nom, extension, taille, catégorie et protection. Le séparateur est le point-virgule, pour Excel en français.

**Ignorés** retire des dossiers de la prochaine analyse et du nettoyage. Le disque entier ne peut pas être ignoré. Il faut relancer l’analyse pour appliquer la liste.

## Nettoyage

Le bouton **Nettoyage** propose quatre groupes, calculés pendant l’analyse. Seuls les fichiers libres sont concernés. Les dossiers, les désinstalleurs et Program Files sont laissés de côté.

- **Temporaires** : fichiers `.tmp`, `.temp`, et dossiers Temp.
- **Caches** : caches d’applications, hors dossiers système.
- **Installateurs** : `.exe`, `.msi` et `.iso` de plus de 5 Mo, si le nom contient « setup » ou « install », ou si le fichier est dans Téléchargements.
- **Doublons** : même nom et même taille, au-dessus de 1 Mo. La copie la plus récente est conservée.

Chaque groupe se coche séparément. **Nettoyer** demande confirmation, puis envoie les fichiers choisis à la corbeille.

## Mise à jour

**Vérifier les mises à jour** interroge les publications GitHub du projet. Si une version plus récente existe, DiskFlow propose de l’installer puis se ferme le temps du remplacement. Le menu à trois barres, à droite du logo, indique le numéro de version et ouvre la page des publications.

Les messages de réussite ou d’échec restent quelques secondes, puis s’effacent en fondu. Les fenêtres qui demandent une confirmation restent jusqu’au clic.
