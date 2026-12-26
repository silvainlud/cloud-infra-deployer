- Ajouter une action pour déclencher un re-déploiement d'un cluster complet. Il faudra donc gérer une nouvelle github action et l'ajouté dans cloud-infra.
- Dans une pipeline d'éxécution en cours d'éxécution  il fudarait pouvoir voire les logs en direct aisni que le workflow associé. Ce dernier devra évoluer end direct pour refléter l'état actuel de la pipeline et permettre une supervision en temps réel.
- Il faut revoit les synthéses des pipeline car beaucoup de pipeline n'ont pas de synthése
- revoir la dispoition et refond l'interface des pages de tâches afin d'améliorer la lisibilité et la navigation entre les différentes étapes et les logs associés.
- Au démarge du deployer, il faudrait vérifier l'état des clusters et des membres afin de détecter rapidement les éventuels problèmes et d'alerter l'opérateur en conséquence.
- Passer l'ui du deployer en private-app (à faire dans cloud-infra exclusivement)
- Réaliser une rotation des clés des clients keycloak : on chosit les clients concernés et on met à jour leurs clés de manière sécurisée, en s'assurant que les anciens tokens restent valides pendant une période de transition.
- Corrige cette erreur : error: very complex type used. Consider factoring parts into `type` definitions
   --> application/src/keycloak/service.rs:161:17
    |
161 |     brouillons: Mutex<Option<std::sync::Arc<dyn Fn() -> Vec<String> + Send + Sync>>>,
    |                 ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
    |
    = help: for further information visit https://clippy.rust-lang.org/rust-1.101.0/index.html#type_complexity
    = note: `-D clippy::type-complexity` implied by `-D warnings`
    = help: to override `-D warnings` add `#[allow(clippy::type_complexity)]`

error: could not compile `deployer-application` (lib) due to 1 previous error
warning: build failed, waiting for other jobs to finish...
error: could not compile `deployer-application` (lib test) due to 1 previous error
Error: Process completed with exit code 101.
- Gérer la partie optionelle sur les clsuters . par défaut, on ne redémmare/redéploie pas les partie optionnelles du cluster. il existe des groupe d'optionnels : par exemple un  groupe database qui va cotnenir les deux base données et ne sera redéployé que si nécessaire et un autre groupe redis qui ne sera redéployé que si nécessaire. L'idée c'est du redémamre on choisit quels groupes optionnels doivent être inclus dans l'opération. La github action (si déjà développer) ne doit pas prendre en charge les groupes optionnels. Il s'agira donc pour l'instant d'une action manuelle dans le deployer.
Il faudra donc prévoir une interface permettant de sélectionner les groupes optionnels à inclure lors d'un redémarrage ou d'un redéploiement manuel dans le deployer.
- Supprimer des cluster la différence entre redémarrage et redéploiement pour clarifier les actions possibles et éviter toute confusion pour l'opérateur. Aujourd'hui ces deux actions sont les mêmes : en réalité coolify distingue bien les deux mais en réalité il s'agit de la même action côté coolify. Dans les deux cas coolify applique la même opération sur les ressources, et l'interface du deployer doit refléter cette simplification.
- Pouvoir ajouter des clients directement depuis l'interface : l'idée c'est que l'on puisse ajouter des clients sur des stack déployées ou pas encore déployées, sans avoir à passer par des actions manuelles ou des modifications directes dans cloud-infra. Il doit pousser une Pull Request. Puis une fois cette dernière validée et fusionnée, le deployer pourra appliquer les changements depuis l'interface.
