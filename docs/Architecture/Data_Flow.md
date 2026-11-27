# Flux de données

## Import Rise avec dictionnaire de localisation

Dans `src-tauri/src/importer.rs`, l'extraction du payload reste compatible avec
les anciens exports intégrés à `index.html` et les exports récents utilisant
`runtime-data.js`. Avant de créer le projet, `resolve_rise_localized_course`
remplace les références `l10nId` du cours par les valeurs du dictionnaire
`l10n.translations`. Cette étape précède la lecture du titre, le rematching des
activités et la recherche des fichiers médias.

Un dictionnaire unique est utilisé indépendamment de son code de langue déclaré,
qui peut être incohérent avec les textes réels. Les valeurs HTML, Unicode et les
objets médias sont conservés. Aucune traduction n'est produite. Une liaison
absente ou cyclique interrompt l'import avant la création du projet au lieu de
laisser des activités silencieusement vides.

Les dictionnaires ne sont jamais fusionnés. Le résolveur accepte une langue
explicite ; le parcours d'import actuel refuse un paquet à plusieurs
dictionnaires tant que le choix de langue dans l'interface n'est pas raccordé.
Un import par langue devra produire un cours indépendant. L'exception autorisée
pour les émojis du SCORM de recette ne change pas la politique générale.

Les tests `rise_localization_*` couvrent la résolution, les médias, Unicode,
les anciens payloads et les erreurs. Le test facultatif
`imports_real_localized_rise_zip_and_reloads_saved_project` passe par l'import
ZIP réel puis recharge le projet sauvegardé. Il reçoit un paquet privé via
`PAIDEIA_RISE_LOCALIZED_ZIP` et un dossier isolé via
`PAIDEIA_RISE_TEST_DESTINATION` ; aucun contenu du cours de recette n'est inclus
dans le dépôt.

Les blocs Rise `text/table` sont rematchés vers l'activité Texte (`rich-text`).
Le HTML conserve les cellules, leurs fusions, les en-têtes et leurs portées,
les légendes et les styles en ligne. Les classes et attributs du tableau natif
PAIDEIA sont ajoutés pour utiliser le même éditeur et le même rendu responsive.

Les galeries `gallery/centered` et `gallery/carousel` constituées d'images sont
rematchées vers Présentation (`slides`), une image par diapositive, dans l'ordre
source. Les fichiers d'origine, y compris les GIF, les textes et les légendes
sont conservés. Le texte alternatif de l'image est prioritaire sur la description
pédagogique. Cette conversion est signalée comme approximative : la navigation
et l'agrandissement propres à Rise ne sont pas reproduits à l'identique. Les
variantes inconnues restent dans le traitement de secours ; aucune nouvelle
activité Diaporama n'est introduite.

Les blocs Rise `multimedia/embed` contenant une adresse d'intégration HTTPS
valide deviennent une activité HTML personnalisé. Une adresse source commençant
par `//` est explicitée en HTTPS ; le fournisseur et les paramètres de la source
sont conservés, sans téléchargement du contenu distant ni ajout de script.
Les schémas locaux ou exécutables, les adresses avec identifiants et les
structures ambiguës à plusieurs intégrations ne sont pas convertis par cette
règle. Le cadre utilise un format vidéo responsive 16:9, signalé comme conversion
approximative dans le rapport d'import.

Le HTML importé passe ensuite par `CustomHtmlPreview` et sa politique commune
`customHtmlFramePolicy.ts` : les iframes distantes sont bloquées dans l'éditeur
et l'aperçu LMS interne, avec un avis explicite. Le SCORM conserve l'iframe
source et dépend de l'accès au fournisseur. Cette règle est identique pour
YouTube via Embedly et pour le contenu Genially déjà intégré en HTML.

## Cadrage des personnages de mise en situation

Dans `situationalDialogueFraming`, les anciens éléments sans `nodeId` restent
des cadrages par image et par modèle. Les nouvelles entrées portent l’identifiant
de l’écran : une entrée `isDefault: true` issue de l’introduction définit le
cadrage commun du modèle ; les autres sont des réglages individuels d’écran,
indépendants de l’image ou de la pose affichée. La commande Rust vérifie l’écran
et détermine elle-même si celui-ci est une introduction.

La résolution utilise, dans l’ordre : le réglage individuel de l’écran, sa propre
entrée commune s’il s’agit de l’introduction, l’ancien cadrage de l’image, puis
le cadrage commun du modèle. `characterFraming.ts` implémente cette priorité pour
l’éditeur et l’aperçu LMS. Le runtime SCORM dans `commands.rs` applique la même
priorité avec l’attribut `data-node-id`. Aucune copie en masse n’est faite sur les
écrans héritiers : une modification de la valeur commune reste donc dynamique.
Les tests navigateur comparent le rendu React et la fonction du runtime exporté,
et les tests Rust vérifient la persistance et le contenu des archives SCORM.

## Génération des sous-titres vidéo

`src-tauri/src/whisper.rs` extrait une piste PCM avec FFmpeg puis lance le
modèle Whisper Small ou Medium déjà configuré. Les sous-titres utilisent la
sortie JSON détaillée et les repères lexicaux `tokens[].t_dtw` (centièmes de
seconde), avec alignement DTW adapté au modèle. Les champs généraux
`offsets/from/to` ne sont pas utilisés pour dater les paroles : ils peuvent
inclure une longue introduction ou des pauses. Un alignement manquant est
signalé explicitement, sans repli silencieux sur cette horloge générale.
Flash attention est désactivé pour ce parcours car il
désactive le calcul DTW dans le moteur de référence. Aucun modèle VAD ni
téléchargement supplémentaire n'est introduit.

L'audio est traité avec le même découpage pour tous les fichiers : plages
centrales de 20 secondes et contexte de 5 secondes de chaque côté. Une fin
courte est réunie à la dernière plage (45 secondes au maximum avant reprise).
Chaque appel au moteur dispose de son propre contexte de décodage ; les
repères DTW restent exprimés dans le temps de la vidéo complète grâce à
`-ot`. Les plages sont raccordées sur les mots reconnus en commun dans leur
chevauchement, au plus près de la limite centrale. Cela évite de perdre un mot
que les deux alignements placent de part et d'autre de cette limite. Le préfixe
provient de la première analyse, le suffixe de la suivante : aucun mot attendu
n'est ajouté. En l'absence de mots communs, la partition temporelle centrale est
conservée. Ce mécanisme ne dépend ni du nom du fichier ni d'un locuteur attendu.

Si le moteur échoue sur son filtre DTW (`filter_width`), deux reprises au plus
ajoutent chacune 500 ms de contexte disponible en fin de plage. La zone dont
les paroles sont conservées ne change pas. L'erreur est remontée si ces reprises
échouent ; les horaires approximatifs ne servent jamais de solution de repli.

Le découpage de lisibilité utilise les repères temporels fournis : il ne
redistribue plus la durée d'une phrase proportionnellement à la longueur des
mots. Le premier repère lexical détermine le début. Les repères étant des points,
une marge de lecture de 300 ms prolonge leur fin, sans dépasser le début suivant
ni la durée du média. Les pauses restantes d'au moins 500 ms constituent des
frontières de regroupement. Un sous-titre isolé reste visible au moins une
seconde si le début suivant et la fin du média le permettent. Cette durée
d'affichage est distincte des repères acoustiques bruts conservés dans les JSON.
Les annotations non verbales entre crochets et les sorties uniquement
ponctuées ou musicales sont omises. Aucune annonce vocale d'appareil n'est
retirée en raison de l'identité de son locuteur.
Une suite d'au moins trois unités lexicales dont tous les repères DTW sont
confondus au même instant est écartée comme alignement inexploitable. Ce
contrôle temporel ne repose pas sur les mots reconnus : un mot ou un domaine
correctement aligné reste admissible. Il ne constitue pas un détecteur général
de paroles inventées.

La génération demeure un brouillon à relire, en particulier sur la musique et
les bruits : les réglages de reconnaissance ne garantissent pas l'absence
d'hallucinations sur tout fichier. Aucun nom ou domaine n'est interdit par une
liste noire. Le parcours de transcription texte et les pistes déjà sauvegardées
ne sont pas modifiés par le traitement des nouvelles générations de sous-titres.

Le test facultatif `subtitle_generation_runs_the_production_pipeline_on_real_audio`
appelle cette même fonction de production avec les chemins et les phrases
attendues fournis par l'environnement. Les attentes servent uniquement aux
assertions de recette ; elles ne sont jamais injectées dans le moteur ni dans
les sous-titres. Les JSON intermédiaires de recette permettent de comparer les
horloges générales et DTW ainsi que les paroles réellement produites par chaque
plage. Les pistes déjà enregistrées ne sont pas remplacées par ce test.

## Ouverture et sauvegarde

```mermaid
sequenceDiagram
  participant U as Auteur
  participant A as React
  participant T as Tauri
  participant R as Repository
  U->>A: Ouvrir une leçon
  A->>T: load_workspace_state(path)
  T->>R: Lire project.json + audit récent + snapshots
  R-->>T: PaideiaWorkspaceState
  T-->>A: état sérialisé
  A-->>U: éditeur chargé
  U->>A: Enregistrer une activité
  A->>T: update_block(...)
  T->>R: snapshot préalable si requis
  T->>R: écriture atomique + append audit
  T->>T: supprimer les assets devenus orphelins
  R-->>A: nouvel état
```

## Asset média

```mermaid
flowchart LR
  FILE[Fichier choisi] --> CMD[Commande upload]
  CMD --> COPY[Copie dans le dossier projet]
  COPY --> REF[Référence relative dans le modèle]
  REF --> URL[convertFileSrc dans React]
  REF --> SCORM[Copie vers le package SCORM]
  REF --> PRUNE[Nettoyage après mutation confirmée]
  PRUNE --> KEEP[Conserver toute référence encore partagée]
```

## Copier-coller d'un chapitre

```mermaid
sequenceDiagram
  participant U as Auteur
  participant R as React
  participant T as Tauri
  participant F as Système de fichiers
  U->>R: Clic droit sur l'icône de duplication
  R->>R: Mémoriser une copie du chapitre
  U->>R: Coller ici dans une leçon modifiable
  R->>T: inspect_chapter_asset_duplicates
  T-->>R: Doublons binaires éventuels
  R->>U: Choix média par média
  R->>T: paste_chapter
  T->>T: Régénérer et contrôler les identifiants
  T->>F: Réutiliser ou copier les médias
  T->>F: Persister le chapitre complet
  T-->>R: Nouvel état du projet
  R->>R: Consommer le tampon
```

## Annotation

```mermaid
flowchart TD
  SRC[Image source] --> TOOL[Outil annotation]
  STATE[JSON WIP] --> TOOL
  TOOL --> FLAT[Image aplatie]
  TOOL --> STATE
  FLAT --> BLOCK[Référence normale de l'activité]
  BLOCK --> PREVIEW[Aperçu LMS]
  BLOCK --> EXPORT[SCORM]
```

## Export SCORM

```mermaid
sequenceDiagram
  participant A as React
  participant T as Rust
  participant F as Filesystem
  A->>A: afficher la modale de progression
  A->>T: export_scorm_12_to(project, destination)
  T->>F: lire modèle et assets
  T->>T: générer manifeste, HTML, CSS et JS
  T->>T: embarquer snapshot PAIDEIA
  T->>F: écrire le ZIP
  T-->>A: chemin du package
```

### Styles et scripts propres à l’export

Dans [`src-tauri/src/commands.rs`](../../src-tauri/src/commands.rs), `write_scorm_archive` assemble le ZIP. Rust génère le HTML et y fournit les données, les classes, les attributs et les variables CSS. Les fichiers ci-dessous séparent les règles de présentation et les interactions du code Rust. `include_str!` en lit le contenu à la compilation de PAIDEIA.

| Fichier source actuel | Intégration par l’exporteur | Contrat avec le HTML généré |
| --- | --- | --- |
| [`scorm_situational_dialogue.css`](../../src-tauri/src/scorm/scorm_situational_dialogue.css) | `build_scorm_index` l’insère dans un bloc `<style>` d’`index.html`, avec [`dialogueBanner.css`](../../src/components/activities/SituationalDialogueActivity/dialogueBanner.css), partagé avec l’interface. | Les styles ciblent notamment `.block.situational-dialogue` et utilisent des variables comme `--dialogue-action-bg` et `--situational-dialogue-radius`. |
| [`scorm_rich_references.js`](../../src-tauri/src/scorm/scorm_rich_references.js) | `build_scorm_index` intègre le script dans `index.html`. `build_scorm_runtime` l’intègre également dans `js/runtime.js` à partir de la balise de substitution `__PAIDEIA_RICH_REFERENCES__`. Les styles de défilement viennent de [`referenceScroll.css`](../../src/components/rich-text-toolbar/referenceScroll.css). | `setupRichReferences` lit les déclencheurs `data-paideia-reference-id`, les définitions et les cibles de renvoi (`data-paideia-reference-definition`, `data-paideia-bookmark-target` et `data-paideia-bookmark-id`). |

Une modification purement visuelle du SCORM se fait dans le CSS concerné. Une modification de l’ouverture, de la fermeture ou du défilement des fenêtres de renvoi se fait dans le JS et les styles concernés. Si une classe, une variable ou un attribut change, vérifier aussi le HTML produit par Rust. L’éditeur et l’aperçu LMS ont leurs propres styles et partagent certains fichiers avec l’export.

Les deux fichiers sont regroupés dans `src-tauri/src/scorm/`. Les trois chemins `include_str!` dans `commands.rs` pointent vers ce dossier. Après un déplacement ou une modification, générer et ouvrir un ZIP SCORM. Vérifier le rendu des trois modèles de « Mise en situation » aux largeurs prévues et tester les renvois (ouverture, fermeture et défilement d’un contenu long). Pour un style partagé, vérifier aussi l’aperçu LMS.

## Export PDF A4

La commande `generate_pdf_a4` lit la leçon ou extrait son archive dans un dossier temporaire. Elle lance le même exécutable PAIDEIA en mode `--pdf-a4-native`, sans démarrer l’éditeur. Rust lit les ressources du projet, la WebView invisible prépare le modèle et les médias, puis le WebView2 fixe imprime le HTML. Le pilotage utilise l’API native du moteur, sans port de débogage. La capture d’une activité HTML peut employer un serveur de fichiers temporaire limité à `127.0.0.1` et au paquet concerné.

Le PDF est écrit atomiquement à la destination choisie ; les fichiers temporaires sont supprimés ensuite. Le projet, ses journaux et ses observations ne sont pas modifiés. Node.js reste nécessaire à la compilation sur le poste de développement et n’est pas livré avec le générateur PDF.

## Import SCORM

```mermaid
flowchart TD
  ZIP[ZIP sélectionné] --> DETECT[Détection signature]
  DETECT -->|PAIDEIA| NATIVE[Validation snapshot natif]
  DETECT -->|Format tiers reconnu| PARSE[Analyse et rematching]
  NATIVE --> PROJECT[Dossier projet]
  PARSE --> REPORT[Rapports d'import]
  REPORT --> PROJECT
  DETECT -->|Erreur| ERROR[Erreur explicite + journal dev]
```
