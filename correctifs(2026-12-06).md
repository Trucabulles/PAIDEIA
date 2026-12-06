# Correctifs du 6 décembre 2026

## Périmètre

Ce lot corrige les fenêtres vidéo de Points d’intérêt, les commandes de mise en forme d’une citation, le flou des images, le nombre de points dans Chercher dans l’image et le délai d’affichage de l’indicateur de chargement. Il complète les mots-clés d’Arion pour « taille » et ouvre le circuit d’annotation dans l’activité Image. Ces changements sont intégrés à la version 1.1.26340.

## Modifications

| Sujet | Cause constatée | Correction |
| --- | --- | --- |
| Points d’intérêt : optimisation et sous-titres | Le panneau « Média du panneau » est rendu sur le corps de la page avec un `z-index` de 10000. Les fenêtres vidéo, rendues en dehors de ce portail, utilisent des valeurs inférieures. | Les fenêtres d’optimisation, de génération et d’édition des sous-titres sont rendues dans un portail distinct au-dessus du panneau, sans changer l’ordre des autres fenêtres de l’application. |
| Citation : alignement et retrait | Les commandes d’alignement travaillent sur des blocs de paragraphe. Une citation contenant seulement du texte directement à la racine n’en a pas ; l’action pouvait donc rester sans effet jusqu’à la création d’une liste. | Un bloc est créé autour du texte racine avant l’alignement ou le retrait, en conservant les nœuds de texte et la sélection. |
| Image et texte : flou aux bords | L’aperçu et le rendu enregistré prolongeaient le dernier pixel de chaque bord. Ce prolongement constant affaiblissait l’effet de flou près des limites de l’image. | Les pixels situés hors de l’image sont désormais obtenus par réflexion de son contenu pour le filtre SVG et le rendu canvas. Le même principe s’applique aux quatre bords, aux coins et à une zone couvrant toute l’image. |
| Chercher dans l’image : points illimités | Les clics ajoutaient un point sans tenir compte du nombre de zones configurées. | L’ajout s’arrête au nombre de zones, dans la prévisualisation React et dans le moteur SCORM. Les points existants restent déplaçables ou supprimables pour corriger une sélection. |
| Import de média : indicateur tardif | Le contrôle des doublons précédait l’affichage du chargement. Pour un gros fichier, la lecture et le calcul d’empreinte pouvaient durer avant tout retour visuel. | L’indicateur apparaît avant le contrôle des doublons pour les médias de l’éditeur, les médias de Points d’intérêt et la vidéo ajoutée depuis un chemin local. L’interface laisse peindre l’indicateur avant la lecture du fichier. Si un doublon est trouvé, l’indicateur s’efface pendant le choix proposé à l’utilisateur, puis revient pendant l’import. |
| Arion : mot-clé « taille » | La recherche ne proposait pas les trois sujets attendus pour ce terme isolé. | « Taille » propose la taille de police, la taille d’image et la hauteur du bandeau comme rubriques distinctes. Les mots-clés de la documentation Arion sont mis à jour. Aucun redimensionnement automatique n’est déclenché par le terme seul. |
| Activité Image : annotations et flou | Les outils d’annotation du bloc Image et texte n’étaient pas exposés sur l’activité Image. | Le même éditeur d’annotation est disponible sur Image. Le rendu annoté remplace l’image affichée, tandis que la source et l’état restent dans le projet pour une modification ultérieure. Le remplacement, la suppression et le recadrage suivent le circuit existant. Le texte alternatif est conservé. L’export SCORM n’embarque que l’image rendue, sans la source originale qui pourrait contenir un visage non flouté. |

## Vérifications exécutées

- `npx tsc --noEmit` : réussi.
- `npx vite build` : réussi.
- `cargo check --locked` dans `src-tauri` : réussi.
- `node scripts/verify-rich-text-regressions.mjs` : 61 contrôles réussis, dont un nouveau cas de citation avec texte directement à la racine.
- `node scripts/verify-designer-actions.mjs` : réussi ; les trois propositions « taille » ouvrent leurs rubriques respectives.
- `node --experimental-strip-types scripts/verify-editor-media-regressions.mjs` : réussi.
- `node scripts/verify-annotation-resolution.mjs` et `node scripts/verify-annotation-repeat.mjs` : réussis.
- `node scripts/verify-annotation-blur-edges.mjs` : réussi ; la réflexion du rendu enregistré couvre les quatre bords et les coins, y compris si l’image est étroite.
- `node scripts/verify-responsive-contracts.mjs` : réussi.
- `node scripts/verify-find-elements-point-limit.mjs` : réussi ; le script SCORM courant est exécuté dans un DOM simulé, cinq clics sur une activité à deux zones ne créent que deux marqueurs.
- `cargo test --locked scorm_find_elements_caps_marker_count_at_authored_zones` : réussi ; le HTML généré par le véritable moteur d’export contient la limite de points.
- `cargo test --locked image_annotation_exports_only_the_rendered_image_to_scorm` : réussi ; le ZIP SCORM contient le rendu annoté et exclut la source, tandis que les fichiers du projet PAIDEIA conservent la source et l’état d’annotation.
- `node scripts/verify-pdf-model.mjs` : réussi ; le contrat du modèle PDF reste valide.
- `git diff --check` : aucune erreur d’espacement.

## Recette fonctionnelle encore nécessaire

Les vérifications automatiques ci-dessus ne prouvent pas à elles seules le rendu final. Avant livraison, contrôler dans l’application :

1. Points d’intérêt : ouvrir l’optimisation, la génération de sous-titres puis l’éditeur WebVTT depuis « Média du panneau » ; chaque fenêtre doit être visible, utilisable et refermable au-dessus du panneau.
2. Citation : sur une citation neuve puis enregistrée et rouverte, utiliser directement centrage, alignement, retrait et annulation sans créer de liste au préalable.
3. Image et texte : appliquer un flou sur un visage au centre, sur chaque bord, dans un coin et sur l’image entière ; comparer l’aperçu avec le fichier enregistré.
4. Chercher dans l’image : définir plusieurs zones, poser jusqu’au maximum de points, tenter un point supplémentaire, déplacer ou retirer un point, puis recommencer dans un véritable export SCORM.
5. Import : mesurer l’apparition de l’indicateur lors de l’ajout d’une vidéo non optimisée et vérifier le parcours avec ou sans doublon.
6. Arion : saisir « TAILLE », puis choisir chaque proposition et vérifier la rubrique ouverte.
7. Image : annoter et flouter une image, enregistrer puis rouvrir l’annotation ; contrôler le rendu et le texte alternatif dans l’éditeur, la prévisualisation LMS, le SCORM et le PDF. Vérifier aussi le remplacement, la suppression et l’avertissement de recadrage.

La recette SCORM et ces contrôles visuels ne sont pas déclarés réussis tant qu’ils n’ont pas été exécutés sur un paquet et des médias représentatifs.

## Correctif complémentaire après la version 1.1.26340

L’import d’une vidéo dans le panneau d’un point d’intérêt utilisait encore le fichier fourni par le navigateur, puis convertissait son contenu entier en tableau d’octets JavaScript pour la recherche de doublons et la copie. Le WebM de test « First 8K Video from Space » (3 248 630 125 octets) échouait à cette étape dans WebView2, tandis que l’activité Vidéo utilisait déjà un chemin local et une copie native sans chargement intégral en mémoire.

Le bouton vidéo de Points d’intérêt ouvre désormais le même sélecteur natif que l’activité Vidéo. Le contrôle de doublon lit le fichier depuis son chemin par flux ; la copie du fichier vers les ressources du projet est exécutée côté Rust sur un thread bloquant, via un fichier temporaire renommé après copie. La référence du média et de sa source est ensuite conservée dans le point d’intérêt comme auparavant. Les parcours image, audio et sous-titres ne changent pas.

Vérifications : construction de l’interface et `cargo check --locked` réussis ; test Rust de copie et de réutilisation d’un doublon réussi ; test Rust avec le WebM réel de 3,25 Go réussi (taille et portions au début, au milieu et à la fin identiques après copie). Après reprise sur le nouveau poste, la construction de l’interface, `cargo check --locked` et le test du modèle PDF ont de nouveau réussi. L’import du WebM dans l’application de développement a été validé par l’utilisateur. La prévisualisation LMS et l’export SCORM n’ont pas été testés séparément. Ce correctif n’est pas encore inclus dans une nouvelle version publiée.
